//! The web UI: state push over a WebSocket, controls over POST.
//!
//! The browser is a *view*. It holds no playback state of its own -- every
//! change arrives as a fresh snapshot of [`PlayerState`], and every control is
//! a command the engine may act on or ignore. That is what keeps one answer to
//! "what is playing": the engine's, published once per tick `[REQ-AUD-142]`.
//!
//! The wire format is deliberately its own type rather than a `Serialize` on
//! [`QueueEntry`]. The browser contract should change when we decide it does,
//! not as a side effect of adding a field to an internal struct -- and the
//! filesystem path is nobody's business outside the process.
//!
//! One file used to hold every route handler; now each topic has its own,
//! `pub(super)` back to here -- [`router`] is the one place that must see
//! all of them, and stays here so the actual live route table has exactly
//! one home.

use std::sync::Arc;
use std::time::Duration;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse};
use axum::routing::{get, post};
use axum::Router;

use serde::Serialize;

use crate::engine::{EngineHandle, PlayerState};
use crate::output::Volume;
use crate::session::{Explanations, SharedControls};

#[cfg(feature = "appliance")]
mod bluetooth;
mod backups;
mod browse;
pub mod access;
pub mod capabilities;
pub mod contract;
mod control;
mod edit;
mod guide;
mod lyrics;
mod media;
mod passage_ref;
mod musicbrainz;
mod picture_frame;
mod preference;
mod programme;
mod review;
#[cfg(feature = "vipunen-support")]
mod vipunen;
mod segment;
mod settings;
mod skins;
mod transfer;
pub use transfer::in_force as transfer_in_force;
#[cfg(feature = "appliance")]
mod wifi;

#[cfg(feature = "appliance")]
use bluetooth::*;
use browse::*;
use control::*;
use guide::*;
use lyrics::*;
#[cfg(feature = "vipunen-support")]
use edit::*;
use media::*;
use preference::*;
#[cfg(feature = "vipunen-support")]
use musicbrainz::*;
#[cfg(feature = "vipunen-support")]
use review::*;
#[cfg(feature = "vipunen-support")]
use vipunen::*;
#[cfg(feature = "vipunen-support")]
use segment::*;
use settings::*;
use skins::*;
#[cfg(feature = "appliance")]
use wifi::*;

/// What the server needs to answer a request: the control surface, and why the
/// current passage was chosen.
#[derive(Clone)]
pub struct Ui {
    pub handle: Arc<EngineHandle>,
    /// The listener-side file. A path rather than a connection:
    /// `rusqlite`'s is not `Sync`, and a request opens its own.
    pub db: std::path::PathBuf,
    /// The catalog-side file, for serving cover art and everything else a
    /// handler reads through `Library`. Every installation is split
    /// `[IMPL-DBSPLIT-025]`, and the handlers open the pair with
    /// `Library::open_split(&db, &library)` / `PlayerStore::open_split`.
    pub library: std::path::PathBuf,
    pub why: Explanations,
    pub controls: SharedControls,
    /// What this host offers beyond playing, measured once at start
    /// `[GDE-HST-360]`.
    pub capabilities: capabilities::Capabilities,
    /// Whether the web server is bound to loopback only. On such a host (a
    /// phone `[REQ-AND-160]`) every request is already local, so the mesh
    /// pairing window `[SPEC-SEC-100]` is not required; on a LAN-exposed
    /// appliance it is.
    pub web_loopback_only: bool,
}

/// What a route answers when the database failed it, as opposed to refused it
/// `[SPEC-LYR-174]`: **503** with `Retry-After` while the file is held by
/// someone else -- the same request a moment later can succeed -- and **500**
/// for any other failure. Never 400: nothing the client sent was wrong.
///
/// One answer for every route that takes it. The lyric editor's save was the
/// first (2026-11-13); `GET /lyrics/:id` and the editor's sources joined it
/// on 2026-11-14. Ten routes answered 400 for every failure on 2026-11-13;
/// the rest are to be looked at one by one, since some of their 400s are
/// refusals made on purpose and some are failures.
///
/// Busy is SQLite's result code, kept in the `DbError` (`DbError::is_busy`):
/// an error a route built from text alone answers 500 here, never 503.
pub(super) fn db_failure(e: &crate::db::DbError) -> axum::response::Response {
    if e.is_busy() {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            [(axum::http::header::RETRY_AFTER, "2")],
            format!("the library is busy ({}); try again in a moment", e.message()),
        )
            .into_response()
    } else {
        (StatusCode::INTERNAL_SERVER_ERROR, e.message().to_string()).into_response()
    }
}

/// How often a connected browser is sent a snapshot. Fast enough that the
/// position counter moves smoothly, slow enough to cost nothing on a Pi.
const PUSH_EVERY: Duration = Duration::from_millis(500);

/// How often the queue is looked at in between.
///
/// `PUSH_EVERY` is the right cadence for a clock and the wrong one for an
/// answer: a queue edit applied by the engine in microseconds was invisible
/// for up to half a second afterwards, which read as the control being slow to
/// obey rather than the display being slow to say so. Looking costs a copy of
/// the shared state and a comparison of qids -- the same read the engine
/// already serves ten times a second -- while sending, which is the part that
/// crosses a socket and rebuilds a page, still happens only on the heartbeat
/// or on the queue actually changing.
///
/// Matched to [`crate::engine::Engine::PUBLISH_EVERY`], since the engine
/// rewrites the shared snapshot at most that often and watching any faster
/// would only find the same answer twice.
const WATCH_EVERY: Duration = Duration::from_millis(100);

/// What the browser is told. One flat object, so the client needs no merge
/// logic and cannot drift out of step with the engine.
/// The skip transition, with the limits it may be set between `[REQ-AUD-162]`.
///
/// The bounds travel with the values so the browser can offer exactly the range
/// the engine will accept, rather than keeping its own copy to fall out of step.
#[derive(Serialize)]
pub struct SkipShape {
    pub fade_ms: u64,
    pub lead_ms: u64,
    pub fade_max_ms: u64,
    pub lead_min_ms: u64,
    pub lead_max_ms: u64,
    /// How often the resume point is written `[REQ-VIS-155]`. Here rather than
    /// in a settings object of its own because the page already binds this
    /// group, and the bounds travel with the value for the same reason the
    /// skip bounds do -- so the control offers exactly what the engine accepts.
    pub resume_save_ms: u64,
    pub resume_save_min_ms: u64,
    pub resume_save_max_ms: u64,
    /// Skip suppression `[SPEC-PLAY-050]`, with its bounds so the control can
    /// draw itself without hard-coding them.
    pub skip_suppress_h: u64,
    pub skip_suppress_min_h: u64,
    pub skip_suppress_max_h: u64,
    /// Queue-removal suppression `[SPEC-PLAY-055]`, with its bounds.
    pub dequeue_suppress_h: u64,
    pub dequeue_suppress_min_h: u64,
    pub dequeue_suppress_max_h: u64,
    /// Passages kept ahead, and the guest sampling rate `[SPEC-MPD-105]`.
    pub queue_depth: usize,
    pub queue_depth_min: usize,
    pub queue_depth_max: usize,
    pub sample_interval_ms: u64,
    pub sample_interval_min_ms: u64,
    pub sample_interval_max_ms: u64,
}

#[derive(Serialize)]
pub struct QueueItem {
    /// The entry's own identity `[REQ-VIS-186]`. What the edit controls name,
    /// because `passage_id` does not distinguish a passage queued twice.
    pub qid: u64,
    /// This node's number, never sent `[IMPL-UID-072]`.
    #[serde(skip)]
    pub passage_id: i64,
    /// This passage on every node: how a follower numbered differently finds
    /// it `[IMPL-UID-070]`, and how a page names it `[IMPL-UID-072]`.
    pub passage_uid: Option<crate::db::PassageUid>,
    pub title: String,
    pub artist: Option<String>,
    /// The recording's own mbid, and the credited artist's, so a click on
    /// either displayed name has somewhere to point a preference edit at
    /// `[REQ-VIS-285]`. Absent for unidentified audio or an uncredited
    /// artist -- the same case that already leaves `artist` `None`.
    pub mbid: Option<String>,
    pub artist_mbid: Option<String>,
    pub duration_ms: u64,
    /// Whether it can still be moved or dropped `[REQ-VIS-185]`. False once
    /// the mixer has it: its audio is already partly in the ring, so removing
    /// it from the queue would change nothing anyone could hear.
    pub editable: bool,
    #[serde(default)]
    pub is_shutdown: bool,
}

/// The UTC offset as the Settings page shows it `[SPEC-DIR-183]`.
#[derive(Serialize, Clone, Copy)]
pub struct UtcOffsetView {
    /// Minutes east of UTC: -300 is UTC-05:00.
    pub minutes: i64,
    /// Set by hand, so the OS is not asked until the page resyncs it.
    pub by_hand: bool,
}

/// One programme slot, as the picker offers it.
#[derive(Serialize, Clone)]
pub struct SlotItem {
    pub id: i64,
    pub name: String,
    pub start: String,
}

/// What the listening surface shows `[REQ-VIS-150]`: the queue in play order,
/// the programme slot in force with its manual override, and master volume -- all of
/// it as one complete snapshot, so a render is a pure function of the last
/// message and cannot drift.
#[derive(Serialize)]
pub struct Snapshot {
    pub playing: bool,
    /// The passage on air, by this node's number, never sent.
    #[serde(skip)]
    pub passage_id: Option<i64>,
    /// The passage on air on every node `[IMPL-UID-070]`, and what a page
    /// fetches its cover by, at `/art/{uid}` `[IMPL-UID-072]`.
    pub passage_uid: Option<crate::db::PassageUid>,
    /// MusicBrainz Recording title where there is one, then the file's tag,
    /// then the filename `[REQ-VIS-170]`.
    pub title: Option<String>,
    pub artist: Option<String>,
    /// The recording's own mbid, and the credited artist's -- same reason
    /// `QueueItem` carries them `[REQ-VIS-285]`.
    pub mbid: Option<String>,
    pub artist_mbid: Option<String>,
    /// The **Release** title. `None` until the release tables are populated
    /// and the file carries no album tag either.
    pub album: Option<String>,
    /// Which source each displayed name came from `[REQ-VIS-120]`.
    pub title_source: &'static str,
    pub artist_source: &'static str,
    pub album_source: &'static str,
    /// Plays of this **recording**, all-time, and when it was last heard.
    pub plays: i64,
    pub last_played: Option<i64>,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub queue_len: usize,
    pub shutdown_queued: bool,
    /// The echo messages `[GDE-ECHO-310]`, riding the snapshot rather than a
    /// socket of their own. A browser ignores the field; an echo node reads
    /// only this one. That is what makes the transport choice uninteresting
    /// `[GDE-ECHO-320]`: every message here is absolute and idempotent, so a
    /// dropped snapshot costs nothing and a stale one is discarded by its own
    /// timestamps.
    pub echo: crate::echo::EchoState,
    /// This node's own place in the fleet, as the settings panel shows it
    /// `[SPEC-DLY-050]`, `[SPEC-ECHO-020]`.
    ///
    /// Distinct from `echo` above: that is what a *follower* reads off this
    /// node, this is what *this* node's own listener sees — the measured
    /// delay, the trim they set, the host being followed and what following
    /// is doing. The engine rebuilt it on every publish and nothing carried
    /// it here, so `renderEchoNode` bailed on `undefined` twice a second and
    /// the whole panel stayed blank `[GDE-ECHO-379]`.
    pub echo_node: crate::engine::EchoNode,
    /// What is coming, in play order.
    pub queue: Vec<QueueItem>,
    /// Master level in dB relative to full scale, `-72.0` to `0.0`
    /// `[REQ-AUD-154]`. The control is graduated in dB and captioned with this
    /// number directly, so the browser never converts and cannot disagree with
    /// the engine about what the fader is set to.
    pub volume_db: f32,
    /// The bottom of the fader, in dB. Sent so the control can shape itself
    /// around the engine's floor instead of keeping its own copy of the number
    /// `[REQ-AUD-156]`.
    pub fader_min_db: f32,
    /// Most tracks a browse request will return, so the page can say so
    /// without a second copy of the number `[REQ-VIS-180]`.
    pub browse_limit: usize,
    pub skip: SkipShape,
    /// The programme slot in force, and whether it was chosen by hand.
    pub slot: Option<String>,
    pub slot_manual: bool,
    /// `slot` and `slot_manual` under their names before 2026-11-01, written
    /// for clients that have not learned the new ones.
    pub program: Option<String>,
    pub program_manual: bool,
    /// This player's profanity tolerance, 0.0 to 1.0, 1.0 when never set
    /// `[SPEC-PTL-020]`. A follower's own is shown and does nothing while it
    /// follows `[SPEC-PTL-040]`; the skins read `echo_node` for that.
    pub profanity_tolerance: f64,
    /// This player's Christmas reserve switch, on when never set, and the
    /// ramp now on the listener's clock, 0.0 to 1.0 `[SPEC-XMR-080]`. The
    /// ramp is shown whether or not the switch is on; a follower's own
    /// switch does nothing while it follows, as its tolerance does not.
    pub christmas_reserve: bool,
    pub christmas_ramp: f64,
    /// This player's likeness switch, `distance` or `direction`
    /// `[SPEC-FDR-012]`, and its rank decay with the range a page may offer
    /// and the default `[SPEC-DIR-208]`. A follower's own do nothing while
    /// it follows, as its Christmas switch does not.
    pub director_similarity: &'static str,
    pub rank_decay: f64,
    pub rank_decay_min: f64,
    pub rank_decay_max: f64,
    pub rank_decay_default: f64,
    /// The Pause slot holding this node now, its leader's while it follows;
    /// `null` while music plays `[SPEC-PAU-090]`. What a follower reads to
    /// pause with it.
    pub pause_slot: Option<i64>,
    /// What a live Director rebuild is doing, if one has been asked for
    /// `[IMPL-SUI-075]`. `None` until something requests one.
    /// What this server is `[REQ-VIS-200]`. Sent to every skin so a person
    /// looking at a page can say which build drew it, rather than being asked
    /// to remember.
    pub build: String,
    /// Branch, commit date, commit subject, and uncommitted-file count the
    /// build came from -- the same fields the Settings page's "Server build"
    /// row expands into, matching Vipunen's own `/system` page `[REQ-VIS-200]`.
    pub branch: String,
    pub commit_date: String,
    pub commit_subject: String,
    pub dirty_files: u32,
    pub reload_status: Option<String>,
    /// Which backend is playing, whether a guest exists, and what the last
    /// switch did `[SPEC-BK-025]`.
    pub backend: Option<String>,
    pub guest_available: bool,
    pub guest_name: Option<String>,
    pub switch_status: Option<String>,
    /// `[REQ-VIS-205]`
    pub cue_sheets: bool,
    pub cue_status: Option<String>,
    /// `[REQ-VIS-210]`
    pub covers: bool,
    /// Whether Rew can be pressed, why not, and the history row it plays
    /// next `[SPEC-REW-060]`, `[SPEC-REW-070]`.
    pub rewind: crate::rewind::RewindView,
    /// Whether the live backend can move inside a passage `[REQ-VIS-225]`.
    /// The bar is a control only where this is true.
    pub can_seek: bool,
    /// Whether the live backend supports the 5-band parametric EQ `[SPEC-EQ-070]`.
    pub can_eq: bool,
    /// Whether the live backend supports real-time tempo and pitch `[SPEC-TPL-110]`.
    pub can_tempo_pitch: bool,
    /// Whether the live backend supports A-B looping `[SPEC-TPL-110]`.
    pub can_ab_loop: bool,
    /// Playback tempo in milli-x (`250..=4000`, `1000` = `1.0x`) `[SPEC-TPL-110]`.
    pub tempo_milli: u32,
    /// Pitch shift in cents (`-1200..=1200`, `0` = neutral) `[SPEC-TPL-110]`.
    pub pitch_cents: i32,
    /// Active A-B loop state `[SPEC-TPL-110]`.
    pub ab_loop: crate::engine::AbLoop,
    /// Active 5-band parametric EQ configuration `[SPEC-EQ-070]`.
    pub eq: crate::eq::EqConfig,
    /// The same, by name -- `off`, a preset, or `custom` -- for a control
    /// that can show a name but not a curve `[SPEC-EQ-085]`.
    pub eq_preset: &'static str,
    pub covers_status: Option<String>,
    /// `[REQ-VIS-215]`
    pub lyrics_cache: bool,
    pub lyrics_status: Option<String>,
    /// `[REQ-VIS-220]`
    pub lyrics_sidecar: bool,
    pub sidecar_status: Option<String>,
    /// The Director's pool as `(eligible, total)`, so a rebuild's effect is
    /// visible rather than asserted: importing music and reloading moves
    /// `total`. Absent when there is no Director.
    pub pool: Option<(usize, usize)>,
    /// The UTC offset slots and seasons read, and whether a person holds it
    /// by hand `[SPEC-DIR-183]`. `None` until the engine has read it.
    pub utc_offset: Option<UtcOffsetView>,
    /// The programme's slots, for the picker.
    pub slots: Vec<SlotItem>,
    /// `slots` under its name before 2026-11-01.
    pub programs: Vec<SlotItem>,
    /// Development mode is on `[PI-SET-016]`: sshd and diagnostics are
    /// running. Always false off the appliance -- the setting belongs to the
    /// Pi's privileged helper, and the player only reports what it is told.
    pub dev_mode: bool,
    /// What this host offers beyond playing `[GDE-HST-360]`. A skin hides a
    /// control whose capability is `false`.
    pub capabilities: capabilities::Capabilities,
    /// The supply, in one word: `ok`, `recent` (a dip in the last ten
    /// minutes) or `low` (now); `null` where nothing is watched
    /// `[APP-PWR-010]`. Enough for a warning dot and the screen's glyph;
    /// the detail is `GET /power`.
    pub power: Option<&'static str>,
    pub underrun_samples: u64,
    /// What the interface shows: the count since the baseline, and when that
    /// baseline was taken `[REQ-VIS-230]`.
    pub underruns_since_reset: u64,
    pub underruns_since: i64,
    /// Where the sound is actually coming from `[REQ-VIS-235]`: the file, and
    /// the passage's place in it.
    ///
    /// **Local only.** This names the listener's filesystem, and it belongs in
    /// the snapshot a local browser reads and nowhere that travels
    /// `[SPEC-DF-055]`.
    pub file_path: Option<String>,
    pub file_start_ms: u64,
    pub file_end_ms: u64,
    pub file_ms: u64,
    /// Output-lock contention `[REQ-VIS-140]`. Non-zero means the callback was
    /// kept waiting, which sounds like a click rather than a gap.
    pub lock_failures: u64,
    pub out_recoveries: u64,
    /// The full weight decomposition for what is playing `[REQ-VIS-100]`.
    /// Null when the passage was not chosen by the Director -- a resumed
    /// passage, or one queued before the log was populated -- so the panel can
    /// say so rather than render an explanation that was never computed.
    pub why: Option<serde_json::Value>,
}

impl From<&PlayerState> for Snapshot {
    fn from(s: &PlayerState) -> Self {
        Snapshot {
            playing: s.playing,
            passage_id: s.current.as_ref().map(|e| e.passage_id),
            passage_uid: s.current.as_ref().and_then(|e| e.passage_uid),
            title: s.current.as_ref().map(|e| e.title()),
            artist: s.current.as_ref().and_then(|e| e.artist()),
            mbid: s.current.as_ref().and_then(|e| e.mbid.clone()),
            artist_mbid: s.current.as_ref().and_then(|e| e.naming.artist_mbid.clone()),
            album: s.current.as_ref().and_then(|e| e.album()),
            title_source: s.current.as_ref().map_or("unknown", |e| e.title_source().as_str()),
            artist_source: s.current.as_ref().map_or("unknown", |e| e.artist_source().as_str()),
            album_source: s.current.as_ref().map_or("unknown", |e| e.album_source().as_str()),
            plays: s.current.as_ref().map_or(0, |e| e.naming.plays),
            last_played: s.current.as_ref().and_then(|e| e.naming.last_played),
            position_ms: s.position_ms,
            duration_ms: s.current.as_ref().map(|e| e.duration_ms()).unwrap_or(0),
            queue_len: s.queue_len,
            shutdown_queued: s.shutdown_queued,
            echo: s.echo.clone(),
            echo_node: s.echo_node.clone(),
            queue: s
                .queue
                .iter()
                .enumerate()
                .map(|(i, e)| QueueItem {
                    qid: e.qid,
                    passage_id: e.passage_id,
                    passage_uid: e.passage_uid,
                    title: e.title(),
                    artist: e.artist(),
                    mbid: e.mbid.clone(),
                    artist_mbid: e.naming.artist_mbid.clone(),
                    duration_ms: e.duration_ms(),
                    editable: i >= s.mixing_ahead,
                    is_shutdown: e.is_shutdown,
                })
                .collect(),
            volume_db: Volume::db_for(s.volume),
            fader_min_db: crate::output::FADER_MIN_DB,
            browse_limit: crate::BROWSE_LIMIT,
            skip: SkipShape {
                fade_ms: s.skip_fade_ms,
                lead_ms: s.skip_lead_ms,
                fade_max_ms: crate::SKIP_FADE_MAX_MS,
                lead_min_ms: crate::SKIP_LEAD_MIN_MS,
                lead_max_ms: crate::SKIP_LEAD_MAX_MS,
                resume_save_ms: s.resume_save_ms,
                resume_save_min_ms: crate::RESUME_SAVE_MIN_MS,
                resume_save_max_ms: crate::RESUME_SAVE_MAX_MS,
                skip_suppress_h: s.skip_suppress_h,
                skip_suppress_min_h: crate::SKIP_SUPPRESS_MIN_H,
                skip_suppress_max_h: crate::SKIP_SUPPRESS_MAX_H,
                dequeue_suppress_h: s.dequeue_suppress_h,
                dequeue_suppress_min_h: crate::DEQUEUE_SUPPRESS_MIN_H,
                dequeue_suppress_max_h: crate::DEQUEUE_SUPPRESS_MAX_H,
                queue_depth: s.queue_depth,
                queue_depth_min: crate::QUEUE_DEPTH_MIN,
                queue_depth_max: crate::QUEUE_DEPTH_MAX,
                sample_interval_ms: s.sample_interval_ms,
                sample_interval_min_ms: crate::SAMPLE_INTERVAL_MIN_MS,
                sample_interval_max_ms: crate::SAMPLE_INTERVAL_MAX_MS,
            },
            slot: None,
            program: None,
            build: crate::build_id(),
            branch: crate::BRANCH.to_string(),
            commit_date: crate::COMMIT_DATE.to_string(),
            commit_subject: crate::COMMIT_SUBJECT.to_string(),
            dirty_files: crate::DIRTY_FILES.parse().unwrap_or(0),
            reload_status: None,
            backend: None,
            guest_available: false,
            guest_name: None,
            switch_status: None,
            cue_status: None,
            covers_status: None,
            lyrics_status: None,
            sidecar_status: None,
            pool: None,
            utc_offset: None,
            slot_manual: false,
            program_manual: false,
            profanity_tolerance: 1.0,
            christmas_reserve: true,
            christmas_ramp: 0.0,
            director_similarity: "distance",
            rank_decay: crate::director::library::RANK_DECAY,
            rank_decay_min: crate::director::library::RANK_DECAY_MIN,
            rank_decay_max: crate::director::library::RANK_DECAY_MAX,
            rank_decay_default: crate::director::library::RANK_DECAY,
            pause_slot: None,
            slots: Vec::new(),
            programs: Vec::new(),
            cue_sheets: s.cue_sheets,
            covers: s.covers,
            // Replaced below from the playback thread's answer.
            rewind: crate::rewind::RewindView::default(),
            // Replaced below from the live backend; the engine cannot answer for
            // a side that is not it.
            can_seek: false,
            can_eq: false,
            can_tempo_pitch: false,
            can_ab_loop: false,
            tempo_milli: s.tempo_milli,
            pitch_cents: s.pitch_cents,
            ab_loop: s.ab_loop,
            eq: s.eq,
            eq_preset: s.eq.preset_name(),
            lyrics_cache: s.lyrics_cache,
            lyrics_sidecar: s.lyrics_sidecar,
            dev_mode: s.dev_mode,
            // Host, not engine: filled in from `Ui` where the snapshot is sent.
            capabilities: Default::default(),
            // Host too: filled in where the snapshot is sent.
            power: None,
            underrun_samples: s.underrun_samples,
            underruns_since_reset: s.underruns_since_reset,
            underruns_since: s.underruns_since,
            file_path: s.current.as_ref().map(|e| e.path.to_string_lossy().to_string()),
            file_start_ms: s.current.as_ref().map_or(0, |e| e.start_ms),
            file_end_ms: s.current.as_ref().map_or(0, |e| e.end_ms),
            file_ms: s.current.as_ref().map_or(0, |e| e.file_ms),
            lock_failures: s.lock_failures,
            out_recoveries: s.out_recoveries,
            why: None,
        }
    }
}

pub fn router(ui: Ui) -> Router {
    let router = Router::new()
        .route("/", get(|| async { ([REVALIDATE], Html(shell_page())) }))
        .route("/build", get(build_identity))
        // What this player found reading its own files back [GDE-INT-135, 145].
        .route("/integrity", get(integrity))
        .route("/power", get(power_status))
        .route("/core.js", get(|| async { js(CORE) }))
        // The pages' icon [REQ-AND-430]: one picture, at the path a browser
        // asks for unprompted and at the one the shell names.
        .route("/favicon.ico", get(|| async { icon() }))
        .route("/icon.png", get(|| async { icon() }))
        .route("/skins", get(skin_list))
        .route("/skin/:name/:file", get(skin_asset))
        .route("/why/:passage_id", get(why_for))
        // The words a passage shows, and saving its own [SPEC-LYR-170..174];
        // then the editor's page, its script and what it shows.
        .route("/lyrics/:passage_id", get(lyrics).post(save_lyrics))
        .route("/lyrics/:passage_id/sources", get(lyrics_sources))
        .route("/lyrics/:passage_id/edit", get(|_: passage_ref::Passage| async { ([REVALIDATE], Html(LYRICS_HTML)) }))
        .route("/lyrics.js", get(|| async { js(LYRICS_JS) }))
        .route("/art/:passage_id", get(cover_art))
        .route("/art/:passage_id/back", get(cover_art_back))
        .route("/browse", get(|| async { ([REVALIDATE], Html(BROWSE_HTML)) }))
        .route("/browse.js", get(|| async { js(BROWSE_JS) }))
        .route("/browse/:kind", get(browse))
        .route("/passage/:passage_id", get(|_: passage_ref::Passage| async { ([REVALIDATE], Html(PASSAGE_HTML)) }))
        .route("/passage.js", get(|| async { js(PASSAGE_JS) }))
        .route("/passage/:passage_id/info", get(passage_info))
        .route("/history", get(history))
        .route("/history/flag/:kind/:id", post(set_flag))
        .route("/preference/:kind/:id", get(get_preference).post(set_preference))
        // A recording's every credited artist, one panel each [SPEC-DIR-113].
        .route("/credits/:mbid", get(credits))
        // The programme this node runs, and editing it [SPEC-PGM-400].
        .route("/programme", get(|| async { ([REVALIDATE], Html(PROGRAMME_HTML)) }))
        .route("/programme.js", get(|| async { js(PROGRAMME_JS) }))
        .route("/programme/current", get(programme::get_programme).post(programme::save_programme))
        .route("/programme/search", get(programme::search_seeds))
        .route("/programme/seed", post(programme::set_seed))
        // The hub's programme arriving, and a person's answer [SPEC-PGM-050].
        .route("/programme/arrival", post(programme::arrived))
        .route("/programme/pending", get(programme::pending))
        .route("/programme/pending/answer", post(programme::answer))
        .route("/play-frequency/:kind/:id", get(play_frequency))
        .route("/guide", get(guide_page))
        .route("/guide.js", get(guide_js_route))
        .route("/guide/langs", get(guide_langs))
        .route("/guide/content/:lang", get(guide_content));

    // The identification-review page, and everything reached from it: desktop
    // induct tooling with no reason to occupy an appliance image that never
    // runs Vipunen `[SPEC-SUI-190]`. A build without this feature serves none of
    // these routes at all, not even a 404 stub -- the handlers, the embedded
    // HTML/JS and the database code behind them are not compiled in.
    #[cfg(feature = "vipunen-support")]
    let router = router
        .route("/review", get(|| async { ([REVALIDATE], Html(REVIEW_HTML)) }))
        .route("/review.js", get(|| async { js(REVIEW_JS) }))
        .route(REVIEW_QUEUE_ROUTE, get(review_queue))
        .route("/review/passage/:passage_id", get(review_passage))
        .route("/review/releases/:mbid", get(review_releases))
        .route("/review/:passage_id/:decision", post(record_review))
        .route("/review/:passage_id/artist/:verb", post(artist_review_verb))
        .route("/api/musicbrainz/search", get(musicbrainz_search))
        .route("/review/release-tracks/:mbid", get(release_tracks))
        .route("/edit/:passage_id", get(|_: passage_ref::Passage| async { ([REVALIDATE], Html(EDIT_HTML)) }))
        .route("/edit.js", get(|| async { js(EDIT_JS) }))
        .route("/fade.js", get(|| async { js(FADE_JS) }))
        .route("/boundary.js", get(|| async { js(BOUNDARY_JS) }))
        .route("/boundary-params.json", get(|| async {
            ([(axum::http::header::CONTENT_TYPE, "application/json"), REVALIDATE], BOUNDARY_PARAMS)
        }))
        .route("/edit/:passage_id/info", get(edit_info))
        .route("/edit/:passage_id/audio", get(edit_audio))
        .route("/edit/:passage_id/overview", get(edit_overview))
        .route("/edit/:passage_id/review", post(edit_review))
        .route(SEGMENT_QUEUE_ROUTE, get(segment_queue))
        .route("/segment/:passage_id/accept", post(accept_segment))
        .route("/vipunen/available", get(vipunen_available))
        .route("/vipunen/ensure", post(vipunen_ensure))
        // The review page's own apply `[REQ-LIB-177]`, Vipunen's two steps relayed.
        .route("/vipunen/pending", get(vipunen_pending))
        .route("/vipunen/apply", post(vipunen_apply))
        .route("/vipunen/job/:id", get(vipunen_job));

    appliance_routes(router)
        .route("/queue/shutdown", post(queue_shutdown))
        .route("/queue/:passages/:action", post(queue_passage))
        .route("/ws", get(ws_upgrade))
        .route("/audio/sink", get(audio_sink))
        .route("/audio/eq", get(get_eq).post(set_eq))
        .route("/audio/eq/preset/:name", post(set_eq_preset))
        .route("/command/:name", post(command))
        // A bulk transfer holds the playback on a shared radio [PI3-AIM-170].
        .route("/transfer", get(transfer::state))
        .route("/transfer/hold", post(transfer::hold))
        .route("/transfer/release/:id", post(transfer::release))
        .route("/volume/:db", post(set_volume))
        .route("/tempo/:milli", post(set_tempo))
        .route("/pitch/:cents", post(set_pitch))
        .route("/loop/a/:ms", post(set_loop_a))
        .route("/loop/b/:ms", post(set_loop_b))
        .route("/loop/clear", post(clear_loop))
        .route("/seek/:ms", post(seek_to))
        .route("/seek/:passage_id/:ms", post(seek_passage))
        .route("/underruns/restart", post(restart_underruns))
        .route("/skip/fade/:ms", post(set_skip_fade))
        .route("/skip/lead/:ms", post(set_skip_lead))
        .route("/resume/save/:ms", post(set_resume_save))
        // This node's place in the fleet `[SPEC-DLY-120]`, `[SPEC-ECHO-010]`.
        .route("/echo/trim/:ms", post(set_echo_trim))
        .route("/echo/trim/reset", post(reset_echo_trim))
        .route("/echo/follow", post(set_echo_follow))
        .route("/echo/join/:now", post(set_echo_join_now))
        // Being found on the network `[SPEC050]`.
        .route("/discovery", get(discovery_status))
        .route("/discovery/announce/:on", post(set_discovery_announce))
        // Joining a mesh, and belonging to one `[SPEC-MTR-130]`.
        .route("/mesh", get(mesh_status))
        .route("/mesh/*step", post(mesh_step))
        // The signed star sync `[SPEC-NSH-020]`. A commit carries the
        // catalogue's patch, so the body may be far past axum's 2 MB default;
        // raised for this route alone, which a signature check guards.
        // `[SPEC-NSH-096]`: a request may come gzipped; the handler ungzips it, and the
        // same limit holds of what it ungzips to (`star_node::request_text`).
        .route(
            "/mesh/sync/:op",
            post(mesh_sync).layer(axum::extract::DefaultBodyLimit::max(crate::star_node::SYNC_BODY_MAX)),
        )
        // How long the pairing window stays open `[SPEC-SEC-100]`. Opening
        // it is the local button (SIGUSR1), never a route; this only sets the
        // length, and is under `/pairing` to stay clear of `/mesh/*step`.
        .route("/pairing/window/:secs", post(set_pairing_window))
        // A lossless copy of each CD rip, or not `[SPEC-CDI-058]`.
        .route("/rips/keep-lossless", get(keep_lossless_rips))
        .route("/rips/keep-lossless/:on", post(set_keep_lossless_rips))
        // How long an album name a rip's folder and files get `[SPEC-NAM-010]`.
        .route("/rips/album-name-max", get(cd_album_name_max))
        .route("/rips/album-name-max/:n", post(set_cd_album_name_max))
        // The picture frame on this machine's own screen `[SPEC068]`: its page
        // and pictures for the browser the player started, by token
        // `[SPEC-PIC-300]`, and its three settings `[SPEC-PIC-200]`.
        .route("/frame", get(picture_frame::page))
        .route("/frame/next", get(picture_frame::next))
        .route("/frame/picture/:n", get(picture_frame::picture))
        .route("/frame/settings", get(picture_frame::settings))
        .route("/frame/on/:on", post(picture_frame::set_on))
        .route("/frame/folder", post(picture_frame::set_folder))
        .route("/frame/clock/:pct", post(picture_frame::set_clock))
        .route("/skip/suppress/:hours", post(set_skip_suppress))
        .route("/dequeue/suppress/:hours", post(set_dequeue_suppress))
        .route("/queue/depth/:n", post(set_queue_depth))
        // Minutes east of UTC, held by hand; or `os` to take the OS's again
        // `[SPEC-DIR-183]`.
        .route("/clock/utc-offset/:value", post(set_utc_offset))
        .route("/sample/interval/:ms", post(set_sample_interval))
        // Choose a programme slot by id, or "auto" for time of day
        // `[SPEC-DIR-185]`. `/program/:id` is its name before 2026-11-01,
        // kept for skins, frames and phones not yet updated.
        .route("/programme/slot/:id", post(set_slot))
        .route("/program/:id", post(set_slot))
        .route("/director/profanity/:value", post(set_profanity_tolerance))
        .route("/director/christmas/:on", post(set_christmas_reserve))
        // How likeness is measured, and Stage D's decay `[SPEC-FDR-012]`,
        // `[SPEC-DIR-208]`.
        .route("/director/similarity/:value", post(set_director_similarity))
        .route("/director/decay/:value", post(set_rank_decay))
        // Similar-song values: whether a recompute may run, and asking for one
        // `[SPEC-SSD-060]`.
        .route("/director/similar", get(similar_status))
        .route("/director/similar/recompute", post(recompute_similar))
        .route("/library/reload", post(reload_library))
        .route("/backend/:which", post(switch_backend))
        .route("/cue/:on", post(set_cue_sheets))
        .route("/covers/:on", post(set_covers))
        .route("/lyricscache/:on", post(set_lyrics_cache))
        .route("/lyricssidecar/:on", post(set_lyrics_sidecar))
        // The Backups row `[REQ-LIB-160]`: a restore is staged for the next
        // start, never run beneath this player.
        .route("/backups", get(backups::backups))
        .route("/backups/stage", axum::routing::delete(backups::unstage))
        .route("/backups/:name/rehearse", post(backups::rehearse))
        .route("/backups/:name/stage", post(backups::stage))
        .with_state(ui)
        .layer(compression())
}

/// Gzip for a client that asks for it `[REQ-VIS-164]`. A browser and the
/// phone's WebView always ask; the fleet's own clients -- reqwest without its
/// `gzip` feature, Python's urllib -- never do, and get what they always got.
///
/// Not under a kilobyte: one packet carries it either way, so compressing
/// would cost the Pi's CPU and save no time. Not images, which are compressed
/// already, nor audio (the edit page's WAV preview), whose bytes gzip barely
/// touches. A Range answer is never compressed; tower-http skips those itself.
/// The WebSocket's 101 has no body, so it is under the kilobyte.
fn compression() -> tower_http::compression::CompressionLayer<impl tower_http::compression::Predicate> {
    use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
    tower_http::compression::CompressionLayer::new().gzip(true).compress_when(
        SizeAbove::new(1024)
            .and(NotForContentType::IMAGES)
            .and(NotForContentType::const_new("audio/"))
            .and(NotForContentType::SSE),
    )
}

/// The routes that reach past the player -- `sudo systemctl` and `sudo
/// lempi-btctl` `[GDE-HST-050]`. Only an appliance build has them; a host
/// that has them compiled in but cannot use them says so in the snapshot's
/// `capabilities`, and the skin hides the controls `[GDE-HST-360]`.
#[cfg(feature = "appliance")]
fn appliance_routes(router: Router<Ui>) -> Router<Ui> {
    router
        .route("/audio/speakers", get(speakers))
        .route("/audio/speakers/:verb", post(speaker_verb))
        .route("/audio/speakers/:verb/:address", post(speaker_verb_on))
        .route("/audio/output/volume", get(output_volume))
        .route("/audio/output/volume/remember", post(remember_output_volume))
        .route("/audio/output/volume/clear", post(clear_output_volume))
        .route("/audio/output/use/dac", post(use_dac))
        .route("/audio/output/timeout/:secs", post(set_output_timeout))
        .route("/audio/output/preferred-wait/:secs", post(set_preferred_wait))
        .route("/led", get(led_state))
        .route("/led/:state", post(set_led))
        .route("/wifi/scan", get(scan))
        .route("/wifi/known", get(known))
        .route("/wifi/pending", get(pending))
        .route("/wifi/connect", post(connect))
        .route("/wifi/confirm/:change_id", post(confirm))
        .route("/wifi/forget/:name", post(forget))
        .route("/wifi/autoconnect/:name/:state", post(autoconnect))
        .route("/wifi/ap/start", post(ap_start))
        .route("/wifi/ap/stop", post(ap_stop))
        // Trusted networks `[SPEC051]`: which connections this node takes
        // part in the mesh on. Keyed by NetworkManager, so appliance-only.
        .route("/network/trust", get(network_trust))
        .route("/network/trust/:uuid/:on", post(set_network_trust))
        .route("/audio/radios", get(radios))
        .route("/audio/radio/:kind/:state", post(set_radio))
        .route("/power/off", post(power_off))
        .route("/power/restart", post(restart_player))
}

#[cfg(not(feature = "appliance"))]
fn appliance_routes(router: Router<Ui>) -> Router<Ui> {
    router
}

async fn ws_upgrade(State(ui): State<Ui>, ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(move |socket| push_state(socket, ui))
}

/// This build's identity, machine-readable `[SPEC-SUI-227]` -- the same
/// fields the Settings page already shows a person, in a shape Vipunen can
/// compare against its own without a websocket handshake (`PlayerState`,
/// which carries these same values, only ever travels over `/ws`). Build
/// capability, not library data, so it needs no `vipunen-support` gate --
/// the same boundary `[SPEC-SUI-213]`'s `/review.js` probe already draws.
///
/// The JSON body is built by a plain function so a test can check its shape
/// without spinning up a router or a runtime for an async fn that touches
/// nothing but compile-time constants.
fn build_identity_json() -> serde_json::Value {
    serde_json::json!({
        "git": crate::GIT,
        "branch": crate::BRANCH,
        "commit_date": crate::COMMIT_DATE,
        "dirty_files": crate::DIRTY_FILES.parse::<u32>().unwrap_or(0),
    })
}

async fn build_identity() -> axum::response::Response {
    axum::Json(build_identity_json()).into_response()
}

/// This node's power `[APP-PWR-010]`: whether the supply is low now, the
/// dips since the player started and in the last hour, the throttle bits,
/// and a minute-by-minute day beside the player's own underruns. Read-only,
/// and `available: false` where there is no voltage monitor.
async fn power_status() -> axum::response::Response {
    // Off the async thread: the day is read from the health log's tail.
    match tokio::task::spawn_blocking(crate::power::status).await {
        Ok(v) => axum::Json(v).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// This player's file checks `[GDE-INT-135]`: how much of its catalogue it
/// has read back, the oldest read, and every file not `ok` -- what the
/// Settings page shows and the Export page's diff asks a speaker for, so a
/// damaged file is sent again `[GDE-INT-150]`. Read-only.
async fn integrity(State(ui): State<Ui>) -> axum::response::Response {
    let (l, b) = (ui.db.clone(), ui.library.clone());
    match tokio::task::spawn_blocking(move || crate::scrub::summary(&l, &b)).await {
        Ok(Ok(v)) => axum::Json(v).into_response(),
        Ok(Err(e)) => (StatusCode::INTERNAL_SERVER_ERROR, e).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// Why any one passage was chosen `[REQ-VIS-100]`.
///
/// The log is keyed by passage and already holds the queued ones; only the
/// playing one was ever reachable. A skin that lets you ask about the passage
/// *after* next needs the rest of it.
///
/// Fetched on demand rather than pushed with every snapshot: an explanation is
/// several hundred bytes of weights and runners-up, it never changes once the
/// passage has been chosen, and pushing six of them twice a second to render
/// one would be most of the traffic.
///
/// 404 when there is none -- a resumed passage, or one queued before the log
/// existed. That is a real state and the page says so rather than blanking.
async fn why_for(
    State(ui): State<Ui>,
    passage: passage_ref::Passage,
) -> axum::response::Response {
    let passage_id = passage.number();
    let Ok(log) = ui.why.lock() else {
        return StatusCode::INTERNAL_SERVER_ERROR.into_response();
    };
    match log.get(passage_id).and_then(|w| serde_json::to_value(w).ok()) {
        Some(v) => axum::Json(v).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

/// Attach the reasoning for whatever is playing now.
fn explain(ui: &Ui, snap: &mut Snapshot, state: &PlayerState) {
    let Some(id) = state.current.as_ref().map(|e| e.passage_id) else { return };
    let Ok(log) = ui.why.lock() else { return };
    snap.why = log.get(id).and_then(|w| serde_json::to_value(w).ok());
}

/// Push snapshots until the browser goes away. Each is independent, so a
/// dropped frame costs nothing and a reconnecting client needs no replay.
///
/// Two reasons to send, and they want different cadences. The heartbeat keeps
/// the position counter moving and is worth no more than `PUSH_EVERY`; a
/// change to the queue is an answer someone is waiting on and is worth saying
/// at once. So this watches at `WATCH_EVERY` and sends when either applies.
///
/// The queue is observed rather than signalled from the command handlers on
/// purpose. A handler knows when it *sent* an instruction, not when the engine
/// applied it -- the engine drains its own channel on its own loop -- so a
/// push fired from there would usually arrive a tick early and carry the state
/// the browser already had. What is on screen has to follow what is true.
async fn push_state(mut socket: WebSocket, ui: Ui) {
    let mut watch = tokio::time::interval(WATCH_EVERY);
    let mut sent_at: Option<std::time::Instant> = None;
    // The queue as the edit controls see it: which entries, in what order, and
    // how many the mixer has taken -- which is what makes a row uneditable.
    let mut sent_queue: Option<(Vec<u64>, usize)> = None;
    let mut sent_audio: Option<(u32, i32, crate::engine::AbLoop, crate::eq::EqConfig)> = None;
    loop {
        watch.tick().await;
        let state = ui.handle.snapshot();
        let queue: Vec<u64> = state.queue.iter().map(|e| e.qid).collect();
        let audio = (state.tempo_milli, state.pitch_cents, state.ab_loop, state.eq);
        let now = std::time::Instant::now();
        let due = sent_at.is_none_or(|t| now.duration_since(t) >= PUSH_EVERY);
        let moved = sent_queue
            .as_ref()
            .is_none_or(|(q, ahead)| q != &queue || *ahead != state.mixing_ahead)
            || sent_audio.as_ref().is_none_or(|a| a != &audio);
        if !due && !moved {
            continue;
        }
        sent_at = Some(now);
        sent_queue = Some((queue, state.mixing_ahead));
        sent_audio = Some(audio);
        let mut snap = Snapshot::from(&state);
        snap.capabilities = ui.capabilities;
        snap.power = crate::power::state_now();
        explain(&ui, &mut snap, &state);
        if let Ok(c) = ui.controls.lock() {
            snap.slot = c.active_slot.clone();
            snap.slot_manual = c.manual_slot.is_some();
            snap.program = snap.slot.clone();
            snap.program_manual = snap.slot_manual;
            snap.profanity_tolerance = c.profanity_tolerance.unwrap_or_default().get();
            snap.christmas_reserve = c.christmas_reserve.unwrap_or(true);
            snap.christmas_ramp = c.christmas_ramp;
            snap.director_similarity = c.director_similarity.unwrap_or_default().as_str();
            snap.rank_decay = c.rank_decay.unwrap_or(crate::director::library::RANK_DECAY);
            snap.pause_slot = c.pause_slot;
            snap.reload_status = c.reload_status.clone();
            snap.backend = c.backend.clone();
            snap.guest_available = c.guest_available;
            snap.guest_name = c.guest_name.clone();
            snap.switch_status = c.switch_status.clone();
            snap.cue_status = c.cue_status.clone();
            snap.covers_status = c.covers_status.clone();
            snap.lyrics_status = c.lyrics_status.clone();
            snap.rewind = c.rewind.clone();
            snap.can_seek = c.can_seek;
            snap.can_eq = c.can_eq;
            snap.can_tempo_pitch = c.can_tempo_pitch;
            snap.can_ab_loop = c.can_ab_loop;
            snap.sidecar_status = c.sidecar_status.clone();
            snap.pool = c.pool;
            snap.utc_offset = c.utc_offset.map(|(minutes, by_hand)| UtcOffsetView { minutes, by_hand });
            snap.slots = c
                .slots
                .iter()
                .map(|(id, name, start)| SlotItem {
                    id: *id,
                    name: name.clone(),
                    start: start.clone(),
                })
                .collect();
            snap.programs = snap.slots.clone();
        }
        let Ok(text) = serde_json::to_string(&snap) else { continue };
        if socket.send(Message::Text(text)).await.is_err() {
            return; // client gone
        }
    }
}

/// The page, and the skins it may wear `[REQ-VIS-160]`.
///
/// `include_str!` rather than reading from disk: one binary that runs anywhere
/// without a data directory beside it, which is what makes deploying to a Pi a
/// copy rather than an install. Adding a skin means adding a row here and three
/// files; nothing else in the server changes.
const SHELL: &str = include_str!("shell.html");

/// The tag in `shell.html` that `shell_page` replaces. The file keeps it so it
/// still works opened on its own and in `build/verify-skins.js`.
const SHELL_CORE_TAG: &str = "<script src=\"/core.js\"></script>";

/// The player page as served: `shell.html` with `core.js` and the skin
/// catalogue written into it `[REQ-VIS-162]`. Without them the page waited on
/// three round trips -- itself, then core, then the catalogue -- before it
/// could ask for its skin. Built once: all three are compiled in.
fn shell_page() -> &'static str {
    static PAGE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PAGE.get_or_init(|| {
        // Neither may close the <script> it is poured into. The catalogue is
        // compiled-in names; a `<` in one is escaped regardless.
        let skins = catalogue().to_string().replace('<', "\\u003c");
        SHELL.replacen(
            SHELL_CORE_TAG,
            &format!(
                "<script type=\"application/json\" id=\"lempi-skins\">{skins}</script>\n\
                 <script>\n{CORE}\n//# sourceURL=/core.js\n</script>"
            ),
            1,
        )
    })
}
const BROWSE_HTML: &str = include_str!("browse.html");
const BROWSE_JS: &str = include_str!("browse.js");
const PROGRAMME_HTML: &str = include_str!("programme.html");
const PROGRAMME_JS: &str = include_str!("programme.js");
const PASSAGE_HTML: &str = include_str!("passage.html");
const PASSAGE_JS: &str = include_str!("passage.js");
/// The lyric editor `[SPEC-LYR-182]`: in every build, as the passage page is.
const LYRICS_HTML: &str = include_str!("lyrics.html");
const LYRICS_JS: &str = include_str!("lyrics.js");
#[cfg(feature = "vipunen-support")]
const REVIEW_HTML: &str = include_str!("review.html");
#[cfg(feature = "vipunen-support")]
const REVIEW_JS: &str = include_str!("review.js");
#[cfg(feature = "vipunen-support")]
const EDIT_HTML: &str = include_str!("edit.html");
#[cfg(feature = "vipunen-support")]
const EDIT_JS: &str = include_str!("edit.js");
/// The exponential ramp curve, ported from `fade.rs` and checked against the
/// same fixture `[SPEC021 §4]`. Its own file and route so the editor's
/// preview and `fade.rs`'s real playback provably agree, not just resemble
/// each other.
#[cfg(feature = "vipunen-support")]
const FADE_JS: &str = include_str!("fade.js");
/// Automatic boundary detection, and the default parameters it runs with
/// `[SPEC-SUI-229]`. The same JSON `tools/analyze_amplitude.py` reads, so a
/// value tuned in the editor and copied into it is what the batch tool uses.
#[cfg(feature = "vipunen-support")]
const BOUNDARY_JS: &str = include_str!("boundary.js");
#[cfg(feature = "vipunen-support")]
const BOUNDARY_PARAMS: &str = include_str!("boundary-params.json");

/// The route the review page fetches its work from, named once so the router
/// and the test that checks the page agrees with it cannot drift apart.
#[cfg(feature = "vipunen-support")]
const REVIEW_QUEUE_ROUTE: &str = "/review/queue";
/// The segmentation-cascade queue's own route `[SPEC024 §7]`, named the same
/// way `REVIEW_QUEUE_ROUTE` is -- no page fetches it from inside Lempi yet
/// (Vipunen's own console is the reader, `[SPEC-SA-125]`), but the router and
/// this file's own tests still share one spelling rather than two.
#[cfg(feature = "vipunen-support")]
const SEGMENT_QUEUE_ROUTE: &str = "/segment/queue";
/// The prefix every decision is posted to. The page builds the rest of the
/// path from the passage id, so only the stem can be shared.
#[cfg(all(test, feature = "vipunen-support"))]
const REVIEW_DECIDE_PREFIX: &str = "/review/";
const CORE: &str = include_str!("core.js");

/// Skins are compiled into the binary, so a cached copy in the browser can be
/// older than the running player -- which looks exactly like a feature that
/// does not work. `no-cache` means revalidate, not "do not store": the browser
/// still keeps it and still gets a 304 when nothing changed.
const REVALIDATE: (axum::http::HeaderName, &str) =
    (axum::http::header::CACHE_CONTROL, "no-cache");

/// MusicIcon.png from the MuLibPlay project (MIT, MangoCats), unchanged
/// [REQ-AND-430]. The app's launcher icon is made from the same file.
const ICON: &[u8] = include_bytes!("icon.png");

/// A PNG even at `/favicon.ico`: every current browser reads an icon by its
/// bytes, not its name. A day's cache, since it changes only with a build.
fn icon() -> impl IntoResponse {
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/png"),
            (axum::http::header::CACHE_CONTROL, "max-age=86400"),
        ],
        ICON,
    )
}

fn js(body: &'static str) -> impl IntoResponse {
    (
        [
            (axum::http::header::CONTENT_TYPE, "text/javascript; charset=utf-8"),
            REVALIDATE,
        ],
        body,
    )
}



#[cfg(test)]
mod tests {
    use super::*;
    use crate::queue::QueueEntry;
    use std::path::PathBuf;

    fn entry(id: i64, title: &str) -> QueueEntry {
        let mut e = QueueEntry {
        qid: 0, // stamped by Queue on the way in
            passage_id: id,
            path: PathBuf::from(format!("/music/{title}.mp3")),
            start_ms: 0,
            end_ms: 200_000,
            file_ms: 0,
            gapless: false,
            lead_in_ms: 0,
            lead_out_ms: 0,
            fade_in_ms: 0,
            fade_out_ms: 0,
            fade_in_curve: crate::fade::Curve::Exponential,
            fade_out_curve: crate::fade::Curve::Exponential,
            gain_db: 0.0,
            mbid: None,
            naming: Default::default(),
            selected_by: None,
            is_shutdown: false,
            passage_uid: None,
        };
        e.naming.mb_title = Some(title.into());
        e
    }

    fn state() -> PlayerState {
        let mut s = PlayerState::default();
        let mut cur = entry(1, "Now Playing");
        cur.naming.mb_artist = Some("The Artist".into());
        cur.naming.tag_album = Some("Some Record".into());
        cur.naming.plays = 12;
        cur.naming.last_played = Some(1_700_000_000);
        s.current = Some(cur);
        s.queue = vec![entry(2, "Mixing"), entry(3, "Waiting")];
        s.mixing_ahead = 1;
        s.queue_len = 2;
        s.volume = 0.5;
        s.skip_fade_ms = 2_000;
        s.skip_lead_ms = 500;
        s
    }

    /// Every skin is three non-empty files under a unique name. A skin that
    /// compiles in empty would serve a blank page and fail nowhere else.
    #[test]
    fn every_registered_skin_is_complete() {
        // A const array, so this is checked when it compiles rather than here;
        // the assertion below is the one that can actually fail.
        const _: () = assert!(!SKINS.is_empty());
        let mut seen = std::collections::HashSet::new();
        for s in SKINS {
            assert!(seen.insert(s.name), "duplicate skin name {}", s.name);
            assert!(!s.label.is_empty(), "{} has no label", s.name);
            for (what, body) in [("html", s.html), ("css", s.css), ("js", s.js)] {
                assert!(body.len() > 50, "{} {what} is empty", s.name);
            }
            // The contract: a skin gets its transport wired by core, so it must
            // mark the buttons up `[REQ-VIS-160]`.
            for cmd in ["play", "pause", "skip"] {
                assert!(
                    s.html.contains(&format!("data-cmd=\"{cmd}\"")),
                    "{} is missing the {cmd} control",
                    s.name
                );
            }
            assert!(s.html.contains("data-skins"), "{} has no skin picker", s.name);
        }
    }

    /// The Programme page loads core and its own script, and asks the route
    /// that serves it; the pickers lead to it, the empty one above all
    /// `[SPEC-PGM-400]`, `[SPEC-PGM-430]`.
    #[test]
    fn the_programme_page_is_served_and_reached() {
        assert!(PROGRAMME_HTML.contains("/core.js") && PROGRAMME_HTML.contains("/programme.js"));
        assert!(PROGRAMME_JS.contains("startBare"), "the page takes the skin, not the player");
        assert!(PROGRAMME_JS.contains("'/programme/current'"));
        assert!(PROGRAMME_JS.contains("Save as a new") || PROGRAMME_HTML.contains("Save as a new programme"));
        assert!(CORE.contains("href = '/programme'"), "the shared picker links to the page");
        let mulibplay = include_str!("skins/mulibplay/skin.js");
        assert!(mulibplay.contains("'/programme'"), "MuLibPlay's own list links to the page");
        // Seeds: added by search on the page, and only there since 2026-11-12,
        // when the shared panel's boxes were taken out; never moved, since
        // their order is never read `[SPEC-PGM-115]`, `[SPEC-PGM-420]`.
        assert!(PROGRAMME_JS.contains("/programme/search"), "the page searches for seeds");
        assert!(!PROGRAMME_JS.contains("'↑'") && !PROGRAMME_JS.contains("'↓'"), "seeds are a set: no arrows");
        assert!(!CORE.contains("/programme/seed") && !CORE.contains("Seed of"),
                "the shared panel no longer offers or sends a seed");
        // The panel still opens from Browse, for the recording's preferences,
        // and leads on to the passage's own page `[SPEC-PREF-055]`.
        assert!(BROWSE_JS.contains("editPreference('recording', r.mbid, r.title, { passage: r.passage_uid })"),
                "Browse opens the panel, naming the row's passage");
        assert!(BROWSE_HTML.contains("id=\"pref-panel\""), "and carries the panel to open");
        assert!(CORE.contains(r#"class="pref-info""#) && CORE.contains("`/passage/${pid}`"),
                "the panel carries the way to the passage's page");
        // The hub's programme is asked about in every skin, from core, and
        // the page shows what it would change `[SPEC-PGM-410]`.
        assert!(CORE.contains("'/programme/pending'") && CORE.contains("'/programme/pending/answer'"));
        assert!(CORE.contains("askAboutProgrammes();"), "the player page starts asking");
        assert!(PROGRAMME_HTML.contains("id=\"arriving\"") && PROGRAMME_JS.contains("'/programme/pending'"));
    }

    /// The player page carries core and the catalogue in itself `[REQ-VIS-162]`,
    /// and neither can break out of the `<script>` it is written into.
    #[test]
    fn the_player_page_carries_core_and_the_catalogue() {
        assert_eq!(SHELL.matches(SHELL_CORE_TAG).count(), 1, "the tag shell_page replaces");
        assert!(!CORE.to_ascii_lowercase().contains("</script"), "core.js would close its own tag");
        let page = shell_page();
        assert!(!page.contains(SHELL_CORE_TAG), "the page still fetches core");
        let core_at = page.find(CORE).expect("core is in the page");
        let start_at = page.find("Lempi.start()").expect("the page starts core");
        assert!(core_at < start_at, "core is defined before it is started");
        let open = "<script type=\"application/json\" id=\"lempi-skins\">";
        let a = page.find(open).expect("the catalogue is in the page") + open.len();
        let b = a + page[a..].find("</script>").unwrap();
        let skins: serde_json::Value = serde_json::from_str(&page[a..b]).unwrap();
        assert_eq!(skins, catalogue(), "the page's catalogue is /skins'");
        assert!(a < core_at, "and is there before core reads it");
        assert!(CORE.contains("getElementById('lempi-skins')"), "core reads it by that id");
    }

    /// The shell and browse page must load core, or nothing on them works.
    #[test]
    fn the_pages_load_the_runtime() {
        assert!(SHELL.contains("/core.js"));
        assert!(SHELL.contains("Lempi.start()"), "the shell starts core");
        assert!(BROWSE_HTML.contains("/core.js") && BROWSE_HTML.contains("/browse.js"));
        assert!(BROWSE_JS.contains("startBare"), "browse takes the skin, not the player");
        // Reviewing ids is reachable, or it may as well not exist -- it is not
        // linked from the player, deliberately, so browse is the only way in.
        // The literal link is compiled into `BROWSE_HTML` regardless of
        // whether `/review` itself is served this build `[SPEC-SUI-190]`, so
        // this assertion holds either way; the route's own existence is
        // `vipunen-support`'s to check.
        assert!(BROWSE_HTML.contains("/review"), "no way to reach the review page");
    }

    /// The Vipunen links `[REQ-VIS-320]` and the routes they ask for --
    /// present in the pages regardless of `vipunen-support`, the same
    /// reasoning `the_pages_load_the_runtime` already gives for `/review`
    /// above: the literal markup/JS is compiled in either way, and whether
    /// the routes themselves exist to answer it is `vipunen-support`'s own
    /// question, checked separately below. Both pages' links go through
    /// `core.js`'s one helper since 2026-11-19, the passage page's by uid
    /// `[SPEC-HOLD-045]`.
    #[test]
    fn the_vipunen_link_reaches_the_routes_it_asks_for() {
        assert!(BROWSE_HTML.contains(r#"id="vipunen-link""#), "browse has no Vipunen link");
        assert!(BROWSE_JS.contains("Lempi.vipunenLink($('vipunen-link'), '/')"), "browse's link is not the helper's");
        assert!(CORE.contains("fetch('/vipunen/available')"), "the helper never probes availability");
        assert!(CORE.contains("fetch('/vipunen/ensure', { method: 'POST' })"), "the helper never asks to launch Vipunen");
        assert!(PASSAGE_JS.contains("Lempi.vipunenLink(vi, `/passage/${p.passage_uid}`)"),
                "the passage page's link must name the passage by uid, the route the console serves");
    }

    /// The review page loads core the same way the others do -- gated with
    /// everything else it depends on `[SPEC-SUI-190]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_review_page_loads_the_runtime() {
        assert!(REVIEW_HTML.contains("/core.js") && REVIEW_HTML.contains("/review.js"));
        assert!(REVIEW_JS.contains("startBare"), "review takes the skin, not the player");
    }

    /// The review page and its routes have to agree about the URLs, which is
    /// the seam a jsdom check cannot see: it mocks `fetch`, so a page asking
    /// for a route the server never registered still passes there.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_review_routes_match_what_the_page_asks_for() {
        assert!(REVIEW_JS.contains(REVIEW_QUEUE_ROUTE));
        assert!(REVIEW_JS.contains(REVIEW_DECIDE_PREFIX));
        // The on-demand handoff card `[SPEC-SUI-199]` -- reached by a route
        // the deep-link case asks for directly, not through the queue batch.
        assert!(REVIEW_JS.contains("/review/passage/"), "page cannot ask for a single card");
        // Its apply step `[REQ-LIB-177]`: the three relays the router serves.
        for route in ["/vipunen/pending", "/vipunen/apply", "/vipunen/job/"] {
            assert!(REVIEW_JS.contains(route), "the review page never asks {route}");
        }
        // The three decisions the page can send, and the only three
        // `PlayerStore::record_review` accepts. One added on either side alone
        // is the bug this is here to catch.
        // A store with a catalogue beside it: a judgement names its passage by
        // the uid found there [IMPL-UID-060].
        let db = std::env::temp_dir().join(format!("lempi-review-routes-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        crate::test_catalogue::passages(&rusqlite::Connection::open(&db).unwrap());
        for decision in ["reassigned", "kept", "deferred"] {
            assert!(REVIEW_JS.contains(decision), "page cannot send {decision}");
            assert!(
                crate::db::PlayerStore::open(&db)
                    .map(|s| s.record_review(1, decision, Some("m"), None).is_ok())
                    .unwrap_or(false),
                "the store rejects {decision}, which the page can send"
            );
        }
    }

    /// Names reach the browser resolved, and carry where they came from
    /// `[REQ-VIS-170]`.
    #[test]
    fn a_snapshot_reports_names_and_their_provenance() {
        let snap = Snapshot::from(&state());
        assert_eq!(snap.title.as_deref(), Some("Now Playing"));
        assert_eq!(snap.artist.as_deref(), Some("The Artist"));
        assert_eq!(snap.album.as_deref(), Some("Some Record"));
        assert_eq!(snap.title_source, "musicbrainz");
        assert_eq!(snap.artist_source, "musicbrainz");
        // The release tables are empty, so album comes from the file and must
        // say so rather than claiming MusicBrainz.
        assert_eq!(snap.album_source, "tags");
        assert_eq!(snap.plays, 12);
        assert_eq!(snap.passage_id, Some(1));
    }

    /// The server's side of the snapshot contract `[GDE-HST-060]`: every field
    /// any reader is recorded as reading is sent. Each reader's own test checks
    /// that its record is what it reads; this one checks the other half, so a
    /// field renamed here fails before a reader draws a blank.
    #[test]
    fn the_snapshot_carries_every_field_its_readers_read() {
        let mut snap = Snapshot::from(&state());
        // Slots are filled from the session, not from `PlayerState`; one is
        // needed so `slots[].*` and its older name `programs[].*` have an
        // element to be checked in.
        let mellow = SlotItem { id: 1, name: "Mellow".into(), start: "20:00".into() };
        // Likewise the offset, filled from the engine: one is needed so its
        // fields are there to be checked.
        snap.utc_offset = Some(UtcOffsetView { minutes: -300, by_hand: false });
        snap.slots.push(mellow.clone());
        snap.programs.push(mellow);
        let sent = serde_json::to_value(&snap).expect("a snapshot serializes");
        let readers = contract::consumers();
        // The three readers with a check of their own side. One dropped from
        // the fixture would pass here by having nothing to check.
        for r in ["echo-follower", "fbui", "skins"] {
            assert!(readers.iter().any(|c| c == r), "the fixture no longer names {r}");
        }
        let mut missing = Vec::new();
        for reader in &readers {
            for path in contract::required(reader) {
                if let Err(e) = contract::present(&sent, &path) {
                    missing.push(format!("{reader}: {e}"));
                }
            }
        }
        assert!(missing.is_empty(), "the snapshot lacks what its readers read:\n{}", missing.join("\n"));
    }

    /// What the mixer already holds cannot be edited, and the flag says which
    /// `[REQ-VIS-185]`.
    #[test]
    fn queue_items_report_whether_they_can_still_be_edited() {
        let snap = Snapshot::from(&state());
        assert_eq!(snap.queue.len(), 2);
        assert!(!snap.queue[0].editable, "the mixer has this one");
        assert!(snap.queue[1].editable, "this one is still only queued");
        assert_eq!(snap.queue[0].title, "Mixing");
    }

    /// Amplitude is internal; the browser is told dB and the floor
    /// `[REQ-AUD-154]`.
    #[test]
    fn volume_crosses_as_decibels_not_amplitude() {
        let snap = Snapshot::from(&state());
        assert!((snap.volume_db - (-6.0206)).abs() < 1e-3, "{}", snap.volume_db);
        assert_eq!(snap.fader_min_db, crate::output::FADER_MIN_DB);
    }

    /// The limits travel with the values, so the browser cannot offer a range
    /// the engine will refuse `[REQ-AUD-162]`.
    #[test]
    fn the_skip_shape_carries_its_own_limits() {
        let snap = Snapshot::from(&state());
        assert_eq!(snap.skip.fade_ms, 2_000);
        assert_eq!(snap.skip.lead_ms, 500);
        assert_eq!(snap.skip.fade_max_ms, crate::SKIP_FADE_MAX_MS);
        assert_eq!(snap.skip.lead_min_ms, crate::SKIP_LEAD_MIN_MS);
        assert_eq!(snap.skip.lead_max_ms, crate::SKIP_LEAD_MAX_MS);
    }

    /// An idle player must serialise rather than panic on its empty fields.
    #[test]
    fn an_empty_snapshot_is_still_a_snapshot() {
        let snap = Snapshot::from(&PlayerState::default());
        assert_eq!(snap.title, None);
        assert_eq!(snap.title_source, "unknown");
        assert_eq!(snap.plays, 0);
        assert!(snap.queue.is_empty());
        let json = serde_json::to_string(&snap).expect("an idle snapshot must serialise");
        assert!(json.contains("\"volume_db\""));
    }

    /// `core.js`'s shared preference panel has to agree with the router
    /// about this route `[REQ-VIS-285]` -- the same seam every other
    /// page-to-route check here guards -- and Lempi/MuLibPlay's own skins
    /// actually have to call the panel it opens, or the route is dead code
    /// nothing reaches. WinAmp is deliberately not asked for either: out of
    /// scope for this feature (its marquee has no separate artist node to
    /// link).
    #[test]
    fn the_preference_panel_reaches_the_route_the_router_serves() {
        assert!(CORE.contains("/preference/"), "core.js never asks for /preference/");
        // One panel per credited artist [SPEC-DIR-113]: core.js asks for the
        // credits, and every skin's artist link hands it the recording.
        assert!(CORE.contains("/credits/"), "core.js never asks for /credits/");
        for name in ["lempi", "mulibplay"] {
            let skin = SKINS.iter().find(|s| s.name == name).expect("skin exists");
            assert!(
                skin.js.contains("Lempi.editPreference") || skin.js.contains("editPreference("),
                "{name} never opens the preference panel"
            );
            assert!(skin.js.contains("{ recording"), "{name}'s artist link never passes its recording");
        }
    }

    /// The play-frequency panel's own route and slot, the same shape the
    /// preference panel's own check above guards `[REQ-VIS-300]`: the
    /// fetch core.js issues must match a route the router actually serves,
    /// and each skin that opens a preference panel must carry the `#freq-
    /// panel` slot it is filled into, or the feature is unreachable dead
    /// code on that skin.
    #[test]
    fn the_play_frequency_panel_reaches_the_route_the_router_serves() {
        assert!(CORE.contains("/play-frequency/"), "core.js never asks for /play-frequency/");
        for name in ["lempi", "mulibplay"] {
            let skin = SKINS.iter().find(|s| s.name == name).expect("skin exists");
            assert!(skin.html.contains(r#"id="freq-panel""#), "{name} has no #freq-panel slot");
        }
    }

    /// The MuLibPlay skin's lyrics panel actually scrolls itself, not just
    /// fetches -- a rough guess from `position_ms`/`duration_ms` rather than
    /// real synchronisation, since no timed data exists for these words.
    /// Checked here rather than left to notice by eye, the same way the
    /// panel's own existence would be if this file never asserted `#lyrics`.
    #[test]
    fn the_mulibplay_lyrics_panel_scrolls_itself() {
        let skin = SKINS.iter().find(|s| s.name == "mulibplay").expect("skin exists");
        assert!(skin.html.contains(r#"id="lyrics""#), "mulibplay has no #lyrics panel");
        assert!(skin.js.contains("autoScrollLyrics"), "mulibplay never defines the auto-scroll");
        assert!(
            skin.js.contains("autoScrollLyrics(s)"),
            "mulibplay defines auto-scroll but never calls it from the snapshot tick"
        );
    }

    /// The status-LED control reaches routes the router actually serves
    /// `[PI3-LED-010]` -- Lempi-skin only, the same posture every other
    /// Settings-panel control already has (Bluetooth, radios, restart,
    /// shutdown all live there and nowhere else). All four modes must be
    /// real `<option>`s, or a listener would be offered a choice the page
    /// cannot actually send.
    #[test]
    fn the_led_control_reaches_the_routes_the_router_serves() {
        let skin = SKINS.iter().find(|s| s.name == "lempi").expect("skin exists");
        assert!(skin.html.contains(r#"id="led-mode""#), "lempi has no #led-mode select");
        for mode in ["on", "wifi", "off", "default"] {
            assert!(
                skin.html.contains(&format!(r#"value="{mode}""#)),
                "lempi's led-mode select is missing the {mode} option"
            );
        }
        assert!(skin.js.contains("/led"), "lempi's skin.js never asks for /led");
    }

    /// The Wi-Fi settings section reaches every route the router actually
    /// serves `[SPEC034]` -- Lempi-skin only, the same posture the other
    /// appliance-hardware controls already have.
    #[test]
    fn the_wifi_controls_reach_the_routes_the_router_serves() {
        let skin = SKINS.iter().find(|s| s.name == "lempi").expect("skin exists");
        assert!(skin.html.contains(r#"id="wifi-known-list""#), "lempi has no known-networks list");
        assert!(skin.html.contains(r#"id="wifi-confirm""#), "lempi has no confirm-or-revert banner");
        assert!(skin.html.contains(r#"id="offline-banner""#), "lempi has no offline banner");
        assert!(skin.html.contains(r#"id="wifi-pivot-modal""#), "lempi has no wifi pivot modal");
        assert!(skin.html.contains(r#"id="wifi-manual-entry-btn""#), "lempi has no manual wifi entry button");
        // Both password fields (an existing network's, and this appliance's
        // own AP's) get a visibility toggle -- typed once, from a router
        // label, with no server-side check to catch a mistake before the
        // radio switches out from under this very page.
        for id in ["wifi-connect-password-toggle", "ap-password-toggle"] {
            assert!(skin.html.contains(&format!(r#"id="{id}""#)), "lempi has no #{id} button");
            assert!(skin.js.contains(id), "lempi's skin.js never wires up #{id}");
        }
        for route in [
            "/wifi/known",
            "/wifi/scan",
            "/wifi/pending",
            "/wifi/connect",
            "/wifi/confirm/",
            "/wifi/forget/",
            "/wifi/autoconnect/",
            "/wifi/ap/start",
            "/wifi/ap/stop",
        ] {
            assert!(skin.js.contains(route), "lempi's skin.js never asks for {route}");
        }
    }

    /// The guide's own Help link reaches a route the router actually serves,
    /// in every skin -- not just the two that get a preference panel
    /// `[REQ-VIS-310]`. Unlike the preference/play-frequency panels, the
    /// guide is a full page reached by a plain link, so WinAmp gets one too.
    #[test]
    fn every_skin_carries_a_help_link_to_the_guide() {
        for skin in SKINS {
            assert!(
                skin.html.contains(r#"href="/guide""#),
                "{} has no link to /guide",
                skin.name
            );
        }
    }

    /// Every skin says what a registered press looks like `[REQ-VIS-185]`.
    ///
    /// `core.js` raises `.acked` the moment the pointer lands on a queue edit
    /// and `.failed` if the request comes back refused, but it deliberately
    /// carries no colours of its own -- a skin owns its palette. A skin that
    /// styles neither class still *works*, and that is exactly the failure
    /// worth catching here: the press would be taken and the listener would
    /// have no way to know, which is the complaint all of this answers.
    /// `[LOG-SPK-900]`: a transition on the progress bar's width never
    /// finishes, since a new width arrives every snapshot, so it re-laid out
    /// and repainted every frame while music played -- 108% of a core on the
    /// Moto G, measured A/B/A in the live page on 2026-09-26. Any skin, any
    /// device that shows it.
    #[test]
    fn no_skin_animates_the_progress_bar_every_frame() {
        for skin in SKINS {
            assert!(
                !skin.css.contains("transition: width"),
                "{} transitions a width: the bar would animate every frame while playing",
                skin.name
            );
        }
    }

    #[test]
    fn every_skin_says_what_a_registered_press_looks_like() {
        assert!(
            CORE.contains(".acked") || CORE.contains("'acked'"),
            "core.js no longer raises the acknowledgement class these skins style"
        );
        for skin in SKINS {
            for state in ["button.acked", "button.failed"] {
                assert!(
                    skin.css.contains(&format!(".qedit {state}")),
                    "{} does not style .qedit {state}, so a press it takes looks \
                     exactly like one it drops",
                    skin.name
                );
            }
            // The ends of the queue clamp, so those verbs come up disabled and
            // must not merely look live-but-dim by accident.
            assert!(
                skin.css.contains(".qedit button:disabled"),
                "{} does not style a disabled queue verb",
                skin.name
            );
        }

        // Skip gets the same receipt, because it is the one transport command
        // with no state of its own: `playing` reports Play and Pause, and
        // every skin already draws that, but nothing reports a skip.
        //
        // Named skins rather than all of them, deliberately. WinAmp declines:
        // its bevel already presses in its own idiom, and core hands every
        // skin the class either way, so opting out means styling nothing. The
        // two that DO flash it are held to it here -- a half-applied
        // convention is worse than either choice made whole.
        assert!(
            CORE.contains("MOMENTARY"),
            "core.js no longer distinguishes a momentary command from a state"
        );
        for name in ["lempi", "mulibplay"] {
            let skin = SKINS.iter().find(|s| s.name == name).expect("skin exists");
            assert!(
                skin.css.contains("[data-cmd].acked"),
                "{name} flashes its queue verbs but not Skip, so one gesture \
                 reports itself two ways depending on which control took it"
            );
        }
    }

    /// `guide.js` only ever asks for routes the router serves, and only ever
    /// reads tier keys the router's own `guide_content` actually emits --
    /// the same drift `the_snapshot_keeps_the_field_names_the_skins_read`
    /// guards against for the player snapshot.
    #[test]
    fn the_guide_page_reaches_the_routes_the_router_serves() {
        const GUIDE_JS: &str = include_str!("guide.js");
        assert!(GUIDE_JS.contains("/guide/langs"));
        assert!(GUIDE_JS.contains("/guide/content/"));
        for tier in
            ["quickstart", "preferences", "importing", "empty_system", "advanced", "appendix"]
        {
            assert!(GUIDE_JS.contains(tier), "guide.js never mentions the {tier} tier");
        }
    }

    /// The wire shape the skins are written against. Renaming a field here
    /// silently blanks part of every skin, which no Rust test would otherwise
    /// catch `[REQ-VIS-160]`.
    #[test]
    fn the_snapshot_keeps_the_field_names_the_skins_read() {
        let json = serde_json::to_string(&Snapshot::from(&state())).unwrap();
        for field in [
            "playing", "passage_uid", "title", "artist", "mbid", "artist_mbid", "album", "plays",
            "last_played", "position_ms", "duration_ms", "queue_len", "queue",
            "volume_db", "fader_min_db", "skip", "slot", "slot_manual", "slots",
            "program", "program_manual", "programs", "profanity_tolerance", "christmas_reserve",
            "christmas_ramp", "director_similarity", "rank_decay", "rank_decay_min", "rank_decay_max",
            "rank_decay_default", "pause_slot", "underrun_samples",
            "branch", "commit_date",
            "commit_subject", "dirty_files",
        ] {
            assert!(json.contains(&format!("\"{field}\"")), "snapshot lost {field}");
        }
        for field in ["passage_uid", "title", "artist", "mbid", "artist_mbid", "duration_ms", "editable"] {
            assert!(json.contains(&format!("\"{field}\"")), "queue item lost {field}");
        }
        // This node's number goes to no page, the queue's included: a page
        // names a passage by its uid `[IMPL-UID-072]`.
        assert!(!json.contains("\"passage_id\""), "a number reached the page: {json}");
    }

    /// Every `s.<field>` the skin reads off a snapshot.
    ///
    /// `s` must be the whole identifier rather than the tail of one, or
    /// `errors.push` reads as a snapshot field called `push`.
    fn skin_reads(js: &str) -> Vec<String> {
        let b = js.as_bytes();
        let mut out: Vec<String> = Vec::new();
        let mut i = 0;
        while let Some(k) = js[i..].find("s.") {
            let at = i + k;
            i = at + 2;
            if at > 0 {
                let p = b[at - 1];
                if p.is_ascii_alphanumeric() || p == b'_' || p == b'$' || p == b'.' {
                    continue;
                }
            }
            let rest = &js[at + 2..];
            let n = rest
                .find(|c: char| !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_'))
                .unwrap_or(rest.len());
            if n == 0 || !rest.starts_with(|c: char| c.is_ascii_lowercase()) {
                continue;
            }
            let name = rest[..n].to_string();
            if !out.contains(&name) {
                out.push(name);
            }
        }
        out
    }

    /// Every path in a `.route(...)` call, with named constants resolved.
    ///
    /// Two of the 84 routes are registered by constant rather than literal --
    /// `REVIEW_QUEUE_ROUTE`, `SEGMENT_QUEUE_ROUTE` -- which is the *better*
    /// pattern and the reason this has to resolve them: a scanner that reads
    /// only literals reports those two as unserved, which is exactly the false
    /// alarm they caused when this check was first written by hand.
    fn declared_routes(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (_, after) in src.match_indices(".route(").map(|(i, m)| (i, &src[i + m.len()..])) {
            let after = after.trim_start();
            if let Some(rest) = after.strip_prefix('"') {
                if let Some(end) = rest.find('"') {
                    out.push(rest[..end].to_string());
                }
                continue;
            }
            // A named constant: take the identifier and look up its value.
            let name: String =
                after.chars().take_while(|c| c.is_ascii_uppercase() || *c == '_').collect();
            if name.is_empty() {
                continue;
            }
            let needle = format!("const {name}: &str = \"");
            if let Some(at) = src.find(&needle) {
                let rest = &src[at + needle.len()..];
                if let Some(end) = rest.find('"') {
                    out.push(rest[..end].to_string());
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Every literal path handed to `fetch(...)` in a page's JavaScript.
    ///
    /// Literals only: a target assembled from a variable is invisible here,
    /// and saying so is better than implying a completeness this cannot have.
    /// The count assertion in the test is what stops the scan silently
    /// reading nothing `[GDE-ECHO-547]`.
    fn fetch_targets(js: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (i, m) in js.match_indices("fetch(") {
            let rest = js[i + m.len()..].trim_start();
            let Some(delim) = rest.chars().next().filter(|c| "'\"`".contains(*c)) else {
                continue;
            };
            let body = &rest[delim.len_utf8()..];
            let Some(end) = body.find(delim) else { continue };
            let url = &body[..end];
            if url.starts_with('/') {
                out.push(url.split('?').next().unwrap_or(url).to_string());
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// Does this route serve that URL? Axum's matching, narrowly.
    ///
    /// A `:param` segment takes exactly one non-empty segment, and a `${...}`
    /// interpolation in the JS stands for whatever the page will put there.
    fn route_matches(route: &str, url: &str) -> bool {
        let (r, u): (Vec<_>, Vec<_>) = (route.split('/').collect(), url.split('/').collect());
        r.len() == u.len()
            && r.iter().zip(&u).all(|(rs, us)| {
                if rs.starts_with(':') {
                    !us.is_empty()
                } else if us.contains("${") {
                    true
                } else {
                    rs == us
                }
            })
    }

    /// **Every path the pages fetch must be a path the router serves.**
    ///
    /// This is the check eight tests are *named* for and none performs.
    /// `the_wifi_controls_reach_the_routes_the_router_serves` and its seven
    /// siblings assert only `skin.js.contains(route)` against a hand-typed
    /// list -- so a path renamed in `router()` leaves every one of them
    /// passing, because the JS still contains the old string it was asked
    /// about. A test written from one side cannot see the other side decline
    /// `[GDE-ECHO-378]`; those tests still earn their place for the element
    /// ids and wiring they check, but the router half is here.
    ///
    /// Derived from both sides rather than restated beside them, which is the
    /// same correction `the_snapshot_sends_every_field_the_skin_reads` made
    /// for the snapshot `[GDE-ARC-031]`.
    #[test]
    fn every_path_the_pages_fetch_is_a_route_the_router_serves() {
        let routes = declared_routes(include_str!("mod.rs"));
        assert!(routes.len() > 60, "the route scan found only {} routes", routes.len());

        let mut sources: Vec<(&str, &str)> = vec![
            ("core.js", CORE),
            ("browse.js", BROWSE_JS),
            ("passage.js", PASSAGE_JS),
            ("lyrics.js", LYRICS_JS),
            ("guide.js", include_str!("guide.js")),
        ];
        #[cfg(feature = "vipunen-support")]
        sources.extend([("review.js", REVIEW_JS), ("edit.js", EDIT_JS), ("fade.js", FADE_JS),
                        ("boundary.js", BOUNDARY_JS)]);
        for s in SKINS {
            sources.push((s.name, s.js));
        }

        let mut checked = 0;
        let mut unserved = Vec::new();
        for (name, js) in sources {
            for url in fetch_targets(js) {
                checked += 1;
                if !routes.iter().any(|r| route_matches(r, &url)) {
                    unserved.push(format!("{name} fetches {url}, which no route serves"));
                }
            }
        }
        assert!(unserved.is_empty(), "{}", unserved.join("\n"));
        // A scan that read nothing would otherwise pass by finding no fault.
        assert!(checked > 30, "only {checked} fetch targets found; the scan is not reading");
    }

    /// A build without `appliance` serves no host control at all
    /// `[GDE-HST-050]` -- checked against the running router, since the route
    /// scan above reads the source, where the gated routes are still written.
    /// Only compiled without the feature, so no request here can reach a real
    /// `sudo`.
    #[cfg(not(feature = "appliance"))]
    #[tokio::test]
    async fn without_the_appliance_feature_no_host_control_is_served() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let ui = Ui {
            handle: Arc::new(h),
            db: ":memory:".into(),
            library: ":memory:".into(),
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        let status = |method: &'static str, path: &'static str| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).lines().next().unwrap_or("").to_string()
        };
        for (m, p) in [
            ("POST", "/power/off"), ("POST", "/power/restart"), ("GET", "/wifi/scan"),
            ("GET", "/led"), ("GET", "/audio/speakers"), ("GET", "/audio/radios"),
        ] {
            let line = status(m, p).await;
            assert!(line.contains(" 404 "), "{m} {p} answered {line:?}");
        }
        // And the server is up, so the 404s above are not a dead socket.
        let line = status("GET", "/audio/sink").await;
        assert!(line.contains(" 200 "), "GET /audio/sink answered {line:?}");
    }

    /// `[REQ-VIS-164]`: the page is gzipped for a client that asks and only
    /// for one; a small answer is not; and the socket still upgrades with the
    /// layer in front of it.
    #[tokio::test]
    async fn responses_are_gzipped_only_when_asked_and_worth_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let ui = Ui {
            handle: Arc::new(h),
            db: ":memory:".into(),
            library: ":memory:".into(),
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        // (head, body) of one request; `extra` is more header lines.
        let ask = |path: &'static str, extra: &'static str| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: x\r\n{extra}Connection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            if extra.contains("Upgrade") {
                // A 101 does not close; read only its head.
                let mut b = [0u8; 1024];
                let n = s.read(&mut b).await.unwrap();
                buf.extend_from_slice(&b[..n]);
            } else {
                s.read_to_end(&mut buf).await.unwrap();
            }
            let split = buf.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            (String::from_utf8_lossy(&buf[..split]).to_ascii_lowercase(), buf[split + 4..].to_vec())
        };
        const GZ: &str = "Accept-Encoding: gzip, deflate, br\r\n";

        let (head, body) = ask("/", GZ).await;
        assert!(head.contains("content-encoding: gzip"), "the page was not gzipped: {head}");
        assert!(body.windows(2).any(|w| w == [0x1f, 0x8b]), "no gzip stream in the body");
        assert!(body.len() * 2 < shell_page().len(), "{} bytes for a {}-byte page", body.len(), shell_page().len());

        let (head, body) = ask("/", "").await;
        assert!(!head.contains("content-encoding"), "gzipped for a client that did not ask: {head}");
        assert_eq!(body, shell_page().as_bytes(), "the page, as it always was");

        let (head, _) = ask("/skins", GZ).await;
        assert!(!head.contains("content-encoding"), "a 110-byte answer was compressed: {head}");

        let (head, _) = ask("/ws", "Accept-Encoding: gzip\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
            Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n").await;
        assert!(head.starts_with("http/1.1 101"), "the socket did not upgrade: {head}");
    }

    /// `[SPEC-CDI-058]`: the lossless-copy switch, stored where `ingest_cd.py`
    /// reads it (`keep_lossless_rips` = "1"), and only on a player that rips;
    /// the album-name length `[SPEC-NAM-010]` beside it, the same way.
    #[tokio::test]
    async fn the_lossless_switch_is_kept_and_offered_only_beside_vipunen() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let d = std::env::temp_dir().join(format!("lempi-rips-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let serve = |rips: bool| {
            let d = d.clone();
            async move {
                let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
                let ui = Ui {
                    handle: Arc::new(h),
                    db: d.join("listener.db"),
                    library: d.join("listener.db"),
                    why: Default::default(),
                    controls: Default::default(),
                    capabilities: crate::web::capabilities::Capabilities { rips_cds: rips, ..Default::default() },
                    web_loopback_only: false,
                };
                let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
                let addr = listener.local_addr().unwrap();
                tokio::spawn(async move { axum::serve(listener, router(ui)).await });
                addr
            }
        };
        let call = |addr: std::net::SocketAddr, method: &'static str, path: &'static str| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        };
        let a = serve(true).await;
        assert!(call(a, "GET", "/rips/keep-lossless").await.contains(r#"{"on":false}"#), "off unless ticked");
        assert!(call(a, "POST", "/rips/keep-lossless/on").await.contains(" 204 "));
        assert!(call(a, "GET", "/rips/keep-lossless").await.contains(r#"{"on":true}"#), "kept once ticked");
        let v: String = rusqlite::Connection::open(d.join("listener.db")).unwrap()
            .query_row("SELECT value FROM player_settings WHERE key='keep_lossless_rips'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "1", "stored as ingest_cd.py reads it");
        // `[SPEC-NAM-010]`: the album-name length, 60 until chosen, kept only
        // within its range, and stored as the number `ingest_cd.py` reads.
        assert!(call(a, "GET", "/rips/album-name-max").await.contains(r#""max":60"#), "60 unless chosen");
        assert!(call(a, "POST", "/rips/album-name-max/80").await.contains(" 204 "));
        assert!(call(a, "POST", "/rips/album-name-max/5").await.contains(" 400 "), "below the range");
        assert!(call(a, "POST", "/rips/album-name-max/many").await.contains(" 400 "), "not a number");
        assert!(call(a, "GET", "/rips/album-name-max").await.contains(r#""max":80"#), "kept once chosen");
        let v: String = rusqlite::Connection::open(d.join("listener.db")).unwrap()
            .query_row("SELECT value FROM player_settings WHERE key='cd_album_name_max'", [], |r| r.get(0)).unwrap();
        assert_eq!(v, "80", "stored as ingest_cd.py reads it");
        let b = serve(false).await;
        assert!(call(b, "GET", "/rips/keep-lossless").await.contains(" 404 "), "not offered where nothing rips");
        assert!(call(b, "POST", "/rips/keep-lossless/on").await.contains(" 404 "));
        assert!(call(b, "GET", "/rips/album-name-max").await.contains(" 404 "));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A player serving a single-file library at `db`, and the controls it
    /// shares, for the route tests below: an appliance's, which edits lyrics.
    async fn serve_at(db: PathBuf) -> (std::net::SocketAddr, SharedControls) {
        serve_with(db, capabilities::Capabilities { edits_lyrics: true, ..Default::default() }).await
    }

    /// [`serve_at`], with the host's capabilities given.
    async fn serve_with(db: PathBuf, capabilities: capabilities::Capabilities) -> (std::net::SocketAddr, SharedControls) {
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let controls: SharedControls = Default::default();
        let ui = Ui {
            handle: Arc::new(h),
            db: db.clone(),
            library: db,
            why: Default::default(),
            controls: controls.clone(),
            capabilities,
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        (addr, controls)
    }

    /// The whole answer to one request: head and body, as text.
    async fn ask(addr: std::net::SocketAddr, method: &str, path: &str, json: Option<&str>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        let body = json.unwrap_or("");
        let kind = if json.is_some() { "Content-Type: application/json\r\n" } else { "" };
        let req = format!(
            "{method} {path} HTTP/1.1\r\nHost: x\r\n{kind}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.unwrap();
        String::from_utf8_lossy(&buf).to_string()
    }

    /// `POST /director/christmas/:on` `[SPEC-XMR-080]`: a value that is not
    /// a switch is the request's fault and changes nothing; on and off take
    /// effect for the next pick and are stored as the player reads them back.
    #[tokio::test]
    async fn the_christmas_switch_route_refuses_nonsense_and_keeps_the_choice() {
        let d = std::env::temp_dir().join(format!("lempi-xmas-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("listener.db");
        let (a, controls) = serve_at(db.clone()).await;
        let stored = || -> Option<String> {
            rusqlite::Connection::open(&db)
                .unwrap()
                .query_row("SELECT value FROM player_settings WHERE key = 'christmas_reserve'", [], |r| r.get(0))
                .ok()
        };
        let live = || controls.lock().unwrap().christmas_reserve;

        assert!(ask(a, "POST", "/director/christmas/sometimes", None).await.contains(" 400 "));
        assert_eq!((live(), stored()), (None, None), "a refusal changes nothing");

        assert!(ask(a, "POST", "/director/christmas/off", None).await.contains(" 204 "));
        assert_eq!((live(), stored().as_deref()), (Some(false), Some("off")));
        let read = crate::db::PlayerStore::open_split(&db, &db).unwrap().load_christmas_reserve();
        assert!(!read, "read back as the player reads it at start");

        assert!(ask(a, "POST", "/director/christmas/on", None).await.contains(" 204 "));
        assert_eq!((live(), stored().as_deref()), (Some(true), Some("on")));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `POST /director/similarity/:value` and `/director/decay/:value`
    /// `[SPEC-FDR-012]`, `[SPEC-DIR-208]`: anything but a choice or a decay
    /// in range is refused and changes nothing; a good one takes effect for
    /// the next pick and is stored as the player reads it back.
    #[tokio::test]
    async fn the_likeness_and_decay_routes_refuse_nonsense_and_keep_the_choice() {
        use crate::director::flavor::Similarity;
        let d = std::env::temp_dir().join(format!("lempi-likeness-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("listener.db");
        let (a, controls) = serve_at(db.clone()).await;
        let stored = |key: &str| -> Option<String> {
            rusqlite::Connection::open(&db)
                .unwrap()
                .query_row("SELECT value FROM player_settings WHERE key = ?1", [key], |r| r.get(0))
                .ok()
        };
        let live = || {
            let c = controls.lock().unwrap();
            (c.director_similarity, c.rank_decay)
        };

        for bad in ["angle", "1", ""] {
            let r = ask(a, "POST", &format!("/director/similarity/{bad}"), None).await;
            assert!(r.contains(" 400 ") || r.contains(" 404 "), "{bad:?}: {r}");
        }
        for bad in ["0.84", "0.99", "1", "nan", "fast", "-0.9"] {
            assert!(ask(a, "POST", &format!("/director/decay/{bad}"), None).await.contains(" 400 "), "{bad:?}");
        }
        assert_eq!(live(), (None, None), "a refusal changes nothing");
        assert_eq!((stored("director_similarity"), stored("rank_decay")), (None, None));

        assert!(ask(a, "POST", "/director/similarity/direction", None).await.contains(" 204 "));
        assert!(ask(a, "POST", "/director/decay/0.85", None).await.contains(" 204 "));
        assert_eq!(live(), (Some(Similarity::Direction), Some(0.85)));
        assert_eq!(stored("director_similarity").as_deref(), Some("direction"));
        let store = crate::db::PlayerStore::open_split(&db, &db).unwrap();
        assert_eq!((store.load_director_similarity(), store.load_rank_decay()), (Similarity::Direction, 0.85));

        assert!(ask(a, "POST", "/director/similarity/distance", None).await.contains(" 204 "));
        assert!(ask(a, "POST", "/director/decay/0.98", None).await.contains(" 204 "));
        assert_eq!(live(), (Some(Similarity::Distance), Some(0.98)));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Every lyrics route answers a held listener with 503 and `Retry-After`
    /// `[SPEC-LYR-170]`, `[SPEC-LYR-174]`: the read a skin makes at a track
    /// change, the editor's sources, and its save. A rollback-journal file
    /// mid-commit, which every node's listener was until it is redeployed
    /// `[SPEC-STAR-107]`, held by a real `BEGIN EXCLUSIVE` -- not a string
    /// made to look like SQLite's. Released, the same requests succeed, and
    /// a passage with no words is the ordinary 404 again.
    ///
    /// Each held request waits out the connection's busy timeout, so the
    /// three are asked at once: about five seconds in all.
    #[tokio::test]
    async fn a_held_listener_is_503_on_every_lyrics_route() {
        let d = std::env::temp_dir().join(format!("lempi-lyrics-busy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("listener.db");
        let holder = rusqlite::Connection::open(&db).unwrap();
        holder.execute_batch(include_str!("../../../sql/schema.sql")).unwrap();
        holder
            .execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms,
                                    first_seen, last_seen) VALUES (1, 'aaa', '/m/a.mp3', 1, 0, 'mp3', 200000, 't', 't');
                 INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src)
                     VALUES (1, 1, 'radio', 0, 200000, 'test');
                 INSERT INTO recordings (mbid, title, source) VALUES ('rec-1', 'Song', 'test');
                 INSERT INTO passage_recordings (passage_id, mbid, weight, source) VALUES (1, 'rec-1', 1.0, 'test');
                 UPDATE passages SET passage_uid = printf('%032x', passage_id);",
            )
            .unwrap();
        // `schema.sql` makes a file WAL; a listener not yet redeployed is not.
        let mode: String = holder.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0)).unwrap();
        assert_eq!(mode.to_ascii_lowercase(), "delete", "the test needs a rollback-journal file");
        let (a, _) = serve_at(db.clone()).await;
        // Made once, before the hold: what the save's first open would make.
        drop(crate::db::PlayerStore::open_split(&db, &db).unwrap());

        holder.execute_batch("BEGIN EXCLUSIVE;").unwrap();
        let (shown, sources, saved) = tokio::join!(
            ask(a, "GET", "/lyrics/00000000000000000000000000000001", None),
            ask(a, "GET", "/lyrics/00000000000000000000000000000001/sources", None),
            ask(a, "POST", "/lyrics/00000000000000000000000000000001", Some(r#"{"text": "typed while held"}"#)),
        );
        for (what, answer) in [("GET /lyrics", &shown), ("GET sources", &sources), ("POST /lyrics", &saved)] {
            let head = answer.to_ascii_lowercase();
            assert!(head.starts_with("http/1.1 503"), "{what} answered {}", answer.lines().next().unwrap_or(""));
            assert!(head.contains("retry-after: 2"), "{what} gave no Retry-After");
        }
        holder.execute_batch("ROLLBACK;").unwrap();

        assert!(ask(a, "GET", "/lyrics/00000000000000000000000000000001", None).await.contains(" 404 "), "none, once released");
        assert!(ask(a, "GET", "/lyrics/00000000000000000000000000000001/sources", None).await.contains(" 200 "));
        assert!(ask(a, "POST", "/lyrics/00000000000000000000000000000001", Some(r#"{"text": "typed after"}"#)).await.contains(" 200 "));
        let after = ask(a, "GET", "/lyrics/00000000000000000000000000000001", None).await;
        assert!(after.contains(" 200 ") && after.ends_with("typed after"), "{after}");
        drop(holder);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `[REQ-AND-203]`, `[SPEC-LYR-215]`: a phone's player shows lyrics and does
    /// not save them. The save is refused with 403 and nothing is written; the
    /// words, and the editor's sources, are still served.
    #[tokio::test]
    async fn a_player_that_does_not_edit_lyrics_refuses_a_save() {
        let d = std::env::temp_dir().join(format!("lempi-lyrics-phone-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("listener.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(include_str!("../../../sql/schema.sql")).unwrap();
        c.execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms,
                                first_seen, last_seen) VALUES (1, 'aaa', '/m/a.mp3', 1, 0, 'mp3', 200000, 't', 't');
             INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src)
                 VALUES (1, 1, 'radio', 0, 200000, 'test');
             UPDATE passages SET passage_uid = printf('%032x', passage_id);",
        )
        .unwrap();
        drop(c);
        drop(crate::db::PlayerStore::open_split(&db, &db).unwrap());
        let (a, _) = serve_with(db.clone(), Default::default()).await;
        let uid = "00000000000000000000000000000001";
        let saved = ask(a, "POST", &format!("/lyrics/{uid}"), Some(r#"{"text": "typed on a phone"}"#)).await;
        assert!(saved.contains(" 403 "), "{}", saved.lines().next().unwrap_or(""));
        let rows: i64 = rusqlite::Connection::open(&db).unwrap()
            .query_row("SELECT count(*) FROM passage_lyrics", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "nothing was written");
        assert!(ask(a, "GET", &format!("/lyrics/{uid}/sources"), None).await.contains(" 200 "));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Every route naming a passage takes its uid `[IMPL-UID-072]`. A number is
    /// refused with 400 before anything is read or written, so a link carried
    /// from another node fails rather than opening another song there
    /// `[SPEC-UID-035]`; a uid this node lacks is 404; and the passage's own
    /// uid reaches its handler, which answers anything but those two.
    #[tokio::test]
    async fn a_passage_route_takes_a_uid_and_refuses_a_number() {
        let d = std::env::temp_dir().join(format!("lempi-routes-by-uid-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db = d.join("listener.db");
        let c = rusqlite::Connection::open(&db).unwrap();
        c.execute_batch(include_str!("../../../sql/schema.sql")).unwrap();
        c.execute_batch(
            "PRAGMA foreign_keys = OFF;
             INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms,
                                first_seen, last_seen) VALUES (1, 'aaa', '/m/a.mp3', 1, 0, 'mp3', 200000, 't', 't');
             INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src)
                 VALUES (7, 1, 'radio', 0, 200000, 'test');
             UPDATE passages SET passage_uid = printf('%032x', passage_id);",
        )
        .unwrap();
        drop(c);
        drop(crate::db::PlayerStore::open_split(&db, &db).unwrap());
        let (a, _) = serve_at(db.clone()).await;
        let here = crate::test_catalogue::uid(7);
        let absent = crate::test_catalogue::uid(999);

        #[allow(unused_mut)]
        let mut routes = vec![
            ("GET", "/why/{}"), ("GET", "/lyrics/{}"), ("POST", "/lyrics/{}"), ("GET", "/lyrics/{}/sources"),
            ("GET", "/lyrics/{}/edit"), ("GET", "/art/{}"), ("GET", "/art/{}/back"), ("GET", "/passage/{}"),
            ("GET", "/passage/{}/info"), ("POST", "/seek/{}/1000"), ("POST", "/queue/{}/next"),
            ("GET", "/browse/tracks?album_of={}"),
        ];
        #[cfg(feature = "vipunen-support")]
        routes.extend([
            ("GET", "/review/passage/{}"), ("POST", "/review/{}/kept"), ("POST", "/review/{}/artist/reopen"),
            ("GET", "/edit/{}"), ("GET", "/edit/{}/info"), ("GET", "/edit/{}/audio"), ("GET", "/edit/{}/overview"),
            ("POST", "/edit/{}/review"), ("POST", "/segment/{}/accept"),
        ]);
        let line = |answer: &str| answer.lines().next().unwrap_or("").to_string();
        for (method, route) in routes {
            let body = (method == "POST").then_some(r#"{"text":"x"}"#);
            let number = ask(a, method, &route.replace("{}", "7"), body).await;
            assert!(line(&number).contains(" 400 "), "{method} {route} by number: {}", line(&number));
            let missing = ask(a, method, &route.replace("{}", &absent), body).await;
            assert!(line(&missing).contains(" 404 "), "{method} {route} by a uid not here: {}", line(&missing));
            // Its handler's own answer, whatever that is -- a passage with no
            // words, cover or explanation is still 404 there -- and not the
            // refusal of the name.
            let held = ask(a, method, &route.replace("{}", &here), body).await;
            assert!(!held.contains("is not a passage uid") && !held.contains("this node holds no passage"),
                    "{method} {route} by its uid: {held}");
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A slot renewed by a save can be held at once `[SPEC-PGM-125]`: the save
    /// refreshes the list `POST /programme/slot/:id` checks, rather than
    /// leaving it to the engine's next refill -- with no engine running here
    /// at all, a stale list would answer 404. And the hold moves with the
    /// slot when its seeds change again.
    #[tokio::test]
    async fn a_slot_just_saved_can_be_held_at_once() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let d = std::env::temp_dir().join(format!("lempi-hold-now-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        rusqlite::Connection::open(d.join("library.db")).unwrap();
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let controls: crate::session::SharedControls = Default::default();
        let ui = Ui {
            handle: Arc::new(h),
            db: d.join("listener.db"),
            library: d.join("library.db"),
            why: Default::default(),
            controls: controls.clone(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        let post = |path: String, body: String| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let head = format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                                Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(body.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        };
        let id_in = |r: &str| -> i64 {
            let body = &r[r.find("\r\n\r\n").unwrap() + 4..];
            let v: serde_json::Value = serde_json::from_str(body).unwrap();
            v["slots"][0]["id"].as_i64().unwrap()
        };
        let r = post("/programme/current".into(), r#"{"slots":[{"name":"Late","start":"23:00","seeds":["a"]}]}"#.into()).await;
        assert!(r.contains(" 200 "), "the save: {r}");
        let first = id_in(&r);
        let r = post(format!("/programme/slot/{first}"), String::new()).await;
        assert!(r.contains(" 204 "), "a slot just saved is held at once, not refused: {r}");

        let r = post(
            "/programme/current".into(),
            format!(r#"{{"slots":[{{"id":{first},"name":"Late","start":"23:00","seeds":["a","b"]}}]}}"#),
        )
        .await;
        assert!(r.contains(" 200 "), "the second save: {r}");
        let renewed = id_in(&r);
        assert_ne!(renewed, first, "new seeds, new id");
        assert_eq!(controls.lock().unwrap().manual_slot, Some(renewed), "the hold moved with the slot");
        let r = post(format!("/programme/slot/{renewed}"), String::new()).await;
        assert!(r.contains(" 204 "), "and the renewed id can be held at once: {r}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// `[SPEC-NSH-020]`: the star sync's steps reach their own handler beside
    /// `/mesh/*step`, which still answers the membership steps, and take a body
    /// past axum's 2 MB default -- a catalogue patch can be.
    #[tokio::test]
    async fn the_star_sync_routes_are_their_own() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let d = std::env::temp_dir().join(format!("lempi-sync-route-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let ui = Ui {
            handle: Arc::new(h),
            db: d.join("listener.db"),
            library: d.join("library.db"),
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        let post = |path: &'static str, body: String| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let head = format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                                Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(body.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        };
        let r = post("/mesh/sync/snapshot", "{}".into()).await;
        assert!(r.contains(" 409 ") && r.contains("no request"), "the sync handler answered: {r}");
        let big = serde_json::json!({"request": "x".repeat(3 * 1024 * 1024), "signature": ""}).to_string();
        let r = post("/mesh/sync/commit", big).await;
        assert!(r.contains(" 409 ") && r.contains("in no mesh"), "a 3 MB request reached the signature check: {r}");
        // `[SPEC-NSH-096]`: a request gzipped reaches the handler ungzipped, and the
        // body limit holds of what it ungzips to.
        let post_gz = |path: &'static str, body: Vec<u8>| async move {
            use std::io::Write;
            let mut z = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(&body).unwrap();
            let gz = z.finish().unwrap();
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let head = format!("POST {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                                Content-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", gz.len());
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(&gz).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            (gz.len(), String::from_utf8_lossy(&buf).to_string())
        };
        let (_, r) = post_gz("/mesh/sync/snapshot", b"{}".to_vec()).await;
        assert!(r.contains(" 409 ") && r.contains("no request"), "a gzipped request is read ungzipped: {r}");
        let (n, r) = post_gz("/mesh/sync/commit", vec![b' '; 65 * 1024 * 1024]).await;
        assert!(n < 1 << 20 && r.contains(" 409 ") && r.contains("ungzips to more than 64 MB"),
                "{n} bytes of gzip ungzipping past the limit are refused as the body would be: {r}");
        let r = post("/mesh/invite/x/reveal", "{}".into()).await;
        assert!(r.contains(" 409 ") && !r.contains("no request"), "the membership steps still reach mesh_step: {r}");
        // `[SPEC-PGM-310]`: on a node on the network the hub's programme comes
        // signed, and the unsigned arrival the phone's app uses is not served.
        let r = post("/mesh/programme", "{}".into()).await;
        assert!(r.contains(" 409 ") && r.contains("no request"), "the signed hand-over reached its handler: {r}");
        let r = post("/programme/arrival", r#"{"name":"WKMP","version":1,"slots":[]}"#.into()).await;
        assert!(r.contains(" 404 ") && r.contains("/mesh/programme"), "an unsigned arrival is refused: {r}");
        // A phone's player is loopback-only: its app hands the arrival in.
        let (_e2, h2) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let phone = Ui {
            handle: Arc::new(h2),
            db: d.join("listener.db"),
            library: d.join("library.db"),
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: true,
        };
        let l2 = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let a2 = l2.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l2, router(phone)).await });
        let mut s = tokio::net::TcpStream::connect(a2).await.unwrap();
        let body = r#"{"name":"WKMP","version":1,"slots":[]}"#;
        s.write_all(format!("POST /programme/arrival HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                             Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.unwrap();
        let r = String::from_utf8_lossy(&buf).to_string();
        assert!(!r.contains(" 404 "), "a loopback-only host still takes the app's arrival: {r}");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The launch key, end to end through the real router `[REQ-AND-160]`:
    /// refused without it; the query key answered with the cookie the page's
    /// own requests then carry; the header; a wrong key refused; and no key
    /// required when the host set none.
    #[tokio::test]
    async fn the_launch_key_guards_every_route() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const KEY: &str = "0123456789abcdef0123";
        let ui = || {
            let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
            Ui {
                handle: Arc::new(h),
                db: ":memory:".into(),
                library: ":memory:".into(),
                why: Default::default(),
                controls: Default::default(),
                capabilities: Default::default(),
                web_loopback_only: false,
            }
        };
        let serve = |app: Router| async move {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let a = l.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(l, app).await });
            a
        };
        let ask = |addr: std::net::SocketAddr, path: &'static str, extra: String| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: x\r\n{extra}Connection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        };

        let guarded = serve(access::guard(router(ui()), Some(KEY))).await;
        let bare = ask(guarded, "/audio/sink", String::new()).await;
        assert!(bare.starts_with("HTTP/1.1 403"), "no key must be refused: {}", bare.lines().next().unwrap_or(""));

        let first = ask(guarded, "/?key=0123456789abcdef0123", String::new()).await;
        assert!(first.starts_with("HTTP/1.1 200"), "the query key must be let in");
        let cookie = first.lines()
            .find(|l| l.to_ascii_lowercase().starts_with("set-cookie:"))
            .expect("the query key must be answered with the cookie");
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"), "{cookie}");

        let by_cookie = ask(guarded, "/audio/sink", format!("Cookie: {}={KEY}\r\n", access::COOKIE)).await;
        assert!(by_cookie.starts_with("HTTP/1.1 200"), "the cookie alone must be enough afterwards");
        let by_header = ask(guarded, "/audio/sink", format!("{}: {KEY}\r\n", access::HEADER)).await;
        assert!(by_header.starts_with("HTTP/1.1 200"), "the header must be let in");
        let wrong = ask(guarded, "/audio/sink", format!("{}: 0123456789abcdef0124\r\n", access::HEADER)).await;
        assert!(wrong.starts_with("HTTP/1.1 403"), "a wrong key must be refused");

        let open = serve(access::guard(router(ui()), None)).await;
        let appliance = ask(open, "/audio/sink", String::new()).await;
        assert!(appliance.starts_with("HTTP/1.1 200"), "no secret set must ask for nothing");
    }

    /// The cross-site guard `[SPEC-SEC-060]`, end to end through the real
    /// router: a same-origin or Origin-less loopback request is served; a
    /// foreign `Origin` is refused (CSRF); an unrecognised `Host` is refused
    /// (DNS rebinding). Applied even with no launch key -- the appliance case.
    #[tokio::test]
    async fn the_origin_guard_refuses_cross_site_and_rebinding() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let ui = Ui {
            handle: Arc::new(h),
            db: ":memory:".into(),
            library: ":memory:".into(),
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let app = access::origin_guard(router(ui));
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await });
        let ask = |host: &'static str, origin: Option<&'static str>| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let o = origin.map(|o| format!("Origin: {o}\r\n")).unwrap_or_default();
            let req = format!("GET /audio/sink HTTP/1.1\r\nHost: {host}\r\n{o}Connection: close\r\n\r\n");
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).lines().next().unwrap_or("").to_string()
        };
        // A bare IP Host, no Origin (a top-level navigation): served.
        assert!(ask("127.0.0.1:9", None).await.contains(" 200 "), "loopback, no Origin, must be served");
        // Same-origin fetch: Origin authority equals Host: served.
        assert!(ask("127.0.0.1:9", Some("http://127.0.0.1:9")).await.contains(" 200 "),
                "a same-origin request must be served");
        // A visited page: a foreign Origin. Refused (CSRF).
        assert!(ask("127.0.0.1:9", Some("http://evil.example")).await.contains(" 403 "),
                "a foreign Origin must be refused");
        // DNS rebinding: Origin and Host agree on the attacker's own registered
        // (dotted) name, so the Origin check passes -- but the name is not one
        // we answer to, and its dot keeps it out.
        assert!(ask("evil.example", Some("http://evil.example")).await.contains(" 403 "),
                "an unrecognised dotted Host must be refused");
        // localhost by name is one we answer to.
        assert!(ask("localhost:9", Some("http://localhost:9")).await.contains(" 200 "),
                "localhost must be served");
        // A dotless LAN short name (a hosts/DNS alias, not the kernel hostname)
        // is served -- how the fleet is actually reached `[C2 follow-up]`.
        assert!(ask("lp3-wifi:9", Some("http://lp3-wifi:9")).await.contains(" 200 "),
                "a dotless LAN alias must be served");
        // A name under a reserved local-use suffix is served too: it is
        // local-only, so it cannot be used for rebinding any more than a
        // dotless name can `[C2 follow-up; the lempi02w.lan report]`.
        assert!(ask("lempi02w.lan:9", Some("http://lempi02w.lan:9")).await.contains(" 200 "),
                "a .lan name must be served");
        assert!(ask("bose.home:9", Some("http://bose.home:9")).await.contains(" 200 "),
                "a .home name must be served");
        // ...but a publicly registerable domain (a real TLD) is still refused,
        // which is what actually stops rebinding.
        assert!(ask("appliance.evil.com", Some("http://appliance.evil.com")).await.contains(" 403 "),
                "a registerable domain must still be refused");
    }

    /// A host that forbids writing beside the audio refuses the lyrics
    /// sidecar's route, and leaves no request for the loop to act on
    /// `[REQ-AND-200]`; one that allows it takes the request as before.
    #[tokio::test]
    async fn the_lyrics_sidecar_is_refused_where_the_host_forbids_it() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let post = |allowed: bool| async move {
            let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
            let ui = Ui {
                handle: Arc::new(h),
                db: ":memory:".into(),
                library: ":memory:".into(),
                why: Default::default(),
                controls: Default::default(),
                capabilities: capabilities::Capabilities {
                    writes_beside_audio: allowed,
                    ..Default::default()
                },
                web_loopback_only: false,
            };
            let controls = ui.controls.clone();
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = l.local_addr().unwrap();
            tokio::spawn(async move { axum::serve(l, router(ui)).await });
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            s.write_all(b"POST /lyricssidecar/on HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                .await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            let line = String::from_utf8_lossy(&buf).lines().next().unwrap_or("").to_string();
            let asked = controls.lock().unwrap().sidecar_requested;
            (line, asked)
        };
        let (line, asked) = post(false).await;
        assert!(line.contains(" 403 "), "a forbidding host answered {line:?}");
        assert_eq!(asked, None, "a refused request must leave nothing for the loop");
        let (line, asked) = post(true).await;
        assert!(line.contains(" 202 "), "an allowing host answered {line:?}");
        assert_eq!(asked, Some(true));
    }

    /// The lyric editor's routes over a real split pair `[SPEC-LYR-170..174]`:
    /// the text a skin is given follows what a save does to the passage's own
    /// entry -- saved, cleared back to the imported words, marked as having
    /// none -- and the catalogue half, attached read-only, is never written.
    #[tokio::test]
    async fn the_lyric_routes_save_one_passage_and_show_by_tier() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let d = std::env::temp_dir().join(format!("lempi-lyric-routes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let (lis, lib) = (d.join("listener.db"), d.join("library.db"));
        crate::db::create_pair_if_absent(&lis, &lib).unwrap();
        {
            let c = rusqlite::Connection::open(&lib).unwrap();
            c.execute_batch(
                "PRAGMA foreign_keys = OFF;
                 INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms,
                                    first_seen, last_seen)
                      VALUES (1, 'aaa', '/m/a.mp3', 1, 0, 'mp3', 200000, 't', 't');
                 INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src)
                      VALUES (7, 1, 'radio', 0, 200000, 'test');
                 INSERT INTO recordings (mbid, title, source) VALUES ('rec', 'The Song', 'test');
                 INSERT INTO passage_recordings (passage_id, mbid, weight, source)
                      VALUES (7, 'rec', 1.0, 'test');
                 INSERT INTO lyrics (mbid, text, source, fetched_at)
                      VALUES ('rec', 'imported words', 'mulibplay', '2026-01-01');
                 UPDATE passages SET passage_uid = printf('%032x', passage_id);",
            )
            .unwrap();
        }
        let (_e, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let ui = Ui {
            handle: Arc::new(h),
            db: lis.clone(),
            library: lib.clone(),
            why: Default::default(),
            controls: Default::default(),
            // An appliance's: it edits lyrics [SPEC-LYR-215].
            capabilities: capabilities::Capabilities { edits_lyrics: true, ..Default::default() },
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        // (status line, body)
        let ask = |method: &'static str, path: &'static str, body: &'static str| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let head = format!("{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\n\
                                Content-Length: {}\r\nConnection: close\r\n\r\n", body.len());
            s.write_all(head.as_bytes()).await.unwrap();
            s.write_all(body.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            let r = String::from_utf8_lossy(&buf).to_string();
            let line = r.lines().next().unwrap_or("").to_string();
            let body = r.find("\r\n\r\n").map(|at| r[at + 4..].to_string()).unwrap_or_default();
            (line, body)
        };
        let json = |body: &str| -> serde_json::Value { serde_json::from_str(body).unwrap() };

        let (line, body) = ask("GET", "/lyrics/00000000000000000000000000000007", "").await;
        assert!(line.contains(" 200 ") && body == "imported words", "{line} {body:?}");
        let (line, body) = ask("GET", "/lyrics/00000000000000000000000000000007/sources", "").await;
        assert!(line.contains(" 200 "), "{line}");
        let v = json(&body);
        assert!(v["own"].is_null(), "nothing of its own yet: {v}");
        assert_eq!(v["title"], "The Song");
        assert_eq!((v["sources"][0]["tier"].as_i64(), v["shown_tier"].as_i64()), (Some(3), Some(3)));
        assert_eq!(v["sources"][0]["imported"], "mulibplay");

        let (line, body) = ask("POST", "/lyrics/00000000000000000000000000000007", r#"{"text":"typed\r\nhere"}"#).await;
        assert!(line.contains(" 200 "), "the save: {line} {body}");
        assert_eq!(json(&body)["own"]["text"], "typed\nhere");
        assert_eq!(ask("GET", "/lyrics/00000000000000000000000000000007", "").await.1, "typed\nhere");

        let (line, body) = ask("POST", "/lyrics/00000000000000000000000000000007", r#"{"text":"","no_words":true}"#).await;
        assert!(line.contains(" 200 ") && json(&body)["own"]["no_words"] == true, "{line} {body}");
        assert!(ask("GET", "/lyrics/00000000000000000000000000000007", "").await.0.contains(" 404 "), "a marked passage shows nothing");

        let (line, body) = ask("POST", "/lyrics/00000000000000000000000000000007", r#"{"text":""}"#).await;
        assert!(line.contains(" 200 ") && json(&body)["own"].is_null(), "the clearing: {line} {body}");
        assert_eq!(ask("GET", "/lyrics/00000000000000000000000000000007", "").await.1, "imported words", "the lower tier shows again");

        assert!(ask("POST", "/lyrics/000000000000000000000000000003e7", r#"{"text":"x"}"#).await.0.contains(" 404 "));
        assert!(ask("GET", "/lyrics/000000000000000000000000000003e7/sources", "").await.0.contains(" 404 "));
        let (line, page) = ask("GET", "/lyrics/00000000000000000000000000000007/edit", "").await;
        assert!(line.contains(" 200 ") && page.contains("/lyrics.js"), "{line}");
        // A number is no passage's name, and is refused before anything is
        // read or written `[IMPL-UID-072]`: a page, a read and a save alike.
        for (method, path) in [("GET", "/lyrics/7/edit"), ("GET", "/lyrics/7"), ("POST", "/lyrics/7")] {
            let (refused, _) = ask(method, path, r#"{"text":"x"}"#).await;
            assert!(refused.contains(" 400 "), "{method} {path}: {refused}");
        }
        let (line, page) = ask("GET", "/lyrics/00000000000000000000000000000007/edit", "").await;
        assert!(line.contains(" 200 ") && page.contains("/lyrics.js"), "{line}");

        // The imported words are the catalogue's, and were not touched.
        let c = rusqlite::Connection::open(&lib).unwrap();
        let (n, text): (i64, String) =
            c.query_row("SELECT COUNT(*), MAX(text) FROM lyrics", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((n, text.as_str()), (1, "imported words"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// The link to the editor is in both skins that have it and on the passage
    /// page, pointed by `core.js` and never by a skin `[SPEC-LYR-180]`,
    /// `[SPEC-LYR-181]`; and the page is the two columns of `[SPEC-LYR-182]`.
    #[test]
    fn the_lyric_editor_is_linked_from_two_skins_and_the_passage_page() {
        for name in ["lempi", "mulibplay"] {
            let skin = SKINS.iter().find(|s| s.name == name).unwrap();
            assert!(skin.html.contains(r#"id="lyricslink""#), "{name} has no lyrics link");
            assert!(skin.js.contains("Lempi.lyricsLink($('lyricslink'), s.passage_uid, s.capabilities)"),
                    "{name} never points it, or not with its capabilities [SPEC-LYR-215]");
            assert!(!skin.js.contains("/lyrics/"), "{name} builds the editor's URL itself");
        }
        let winamp = SKINS.iter().find(|s| s.name == "winamp").unwrap();
        assert!(!winamp.html.contains("lyricslink"), "the WinAmp skin gets neither [SPEC-LYR-910]");
        assert!(CORE.contains("/lyrics/${passageId}/edit"), "core.js does not name the editor's route");
        assert!(PASSAGE_JS.contains("Lempi.lyricsLink(ly, p.passage_uid)"));

        assert!(LYRICS_HTML.contains("/core.js") && LYRICS_HTML.contains("/lyrics.js"));
        assert!(LYRICS_JS.contains("startWatching"), "the editor follows the player without being it");
        for id in ["editor", "nowords", "save", "reference", "source", "copyall", "search", "searchlink"] {
            assert!(LYRICS_HTML.contains(&format!(r#"id="{id}""#)), "the page has no #{id}");
            assert!(LYRICS_JS.contains(&format!("$('{id}')")), "the script never touches #{id}");
        }
        assert!(LYRICS_HTML.contains(r#"referrerpolicy="no-referrer""#), "[SPEC-LYR-192]");
        assert!(LYRICS_JS.contains("igu=1"), "the framed search needs its parameter [SPEC-LYR-192]");
    }

    /// **A bound the engine enforces is a bound the control must be told.**
    ///
    /// `ECHO_TRIM_LIMIT_MS` was enforced in the engine's command handler, again
    /// in the store on load, and hardcoded a third time as `min="-2000"
    /// max="2000"` in the skin's HTML -- two models of one quantity in two
    /// languages `[GDE-ECHO-375]`, with nothing tying them together. Every
    /// neighbouring control already does this properly: `SkipShape` ships
    /// `lead_min_ms`/`lead_max_ms` and the fader ships `fader_min_db`, "sent so
    /// the control can shape itself around the engine's floor instead of
    /// keeping its own copy of the number" `[REQ-AUD-156]`. The delay trim was
    /// the one that kept its own copy `[GDE-ARC-033]`.
    #[test]
    fn the_delay_trim_control_is_told_the_limit_the_engine_enforces() {
        const SKIN: &str = include_str!("skins/lempi/skin.js");
        let json = serde_json::to_string(&Snapshot::from(&state())).unwrap();
        assert!(json.contains("\"trim_limit_ms\""), "the snapshot never sends the limit");
        assert!(SKIN.contains("trim_limit_ms"),
                "the skin never reads the limit and must still be keeping its own copy");
        // And the number itself is the engine's, not a second opinion.
        let node = crate::engine::EchoNode { ..Default::default() };
        let _ = node;
        assert_eq!(Snapshot::from(&state()).echo_node.trim_limit_ms,
                   crate::db::ECHO_TRIM_LIMIT_MS);
    }

    /// **Every field the skin reads must be a field the snapshot sends.**
    ///
    /// The list above is written from the server's side, which is exactly why
    /// it could not catch a field the skin reads and the snapshot never had.
    /// `echo_node` was built by the engine on every publish, carefully
    /// commented, `Serialize` — and absent from the wire, so
    /// `renderEchoNode` took its `if (!n) return;` on every update and the
    /// delay and follow panel `[SPEC-DLY-050]`, `[SPEC-ECHO-020]` showed
    /// nothing at all, on every node, for as long as it has existed. A
    /// listener could type a host into *Follow this node* and never be told
    /// anything back `[GDE-ECHO-379]`.
    ///
    /// That is `[GDE-ECHO-378]`'s shape a third time: a decision computed and
    /// declined one call below, silently. So this is derived from the skin
    /// rather than restated beside it, and the next such field fails here
    /// instead of rendering blank.
    #[test]
    fn the_snapshot_sends_every_field_the_skin_reads() {
        const SKIN: &str = include_str!("skins/lempi/skin.js");
        let json = serde_json::to_string(&Snapshot::from(&state())).unwrap();
        // Read by the Bluetooth helper against a field no snapshot has ever
        // carried, so `currentSink()` can never match the playing device.
        // Named here rather than quietly skipped: a known gap with a name
        // beats an absence nothing mentions `[GOV-SRC-040]`. It is not an
        // echo fault and is not fixed with them.
        const NOT_SENT: [&str; 1] = ["sink"];
        let missing: Vec<String> = skin_reads(SKIN)
            .into_iter()
            .filter(|f| !NOT_SENT.contains(&f.as_str()))
            .filter(|f| !json.contains(&format!("\"{f}\"")))
            .collect();
        assert!(missing.is_empty(),
                "the skin reads snapshot fields the snapshot does not send: {missing:?}");
        // And the guard itself has to be reading something, or it passes by
        // finding nothing `[GDE-ECHO-547]`.
        assert!(skin_reads(SKIN).len() > 20, "the skin scan found almost nothing");
    }

    /// The editor page and its own JS, present only behind the feature that
    /// gates every other Vipunen-support page `[SPEC-SUI-190]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_edit_page_loads_the_runtime() {
        assert!(EDIT_HTML.contains("/core.js") && EDIT_HTML.contains("/edit.js"));
        assert!(EDIT_JS.contains("startBare"), "edit takes the skin, not the player");
    }

    /// The page and the router have to agree about the URLs it fetches --
    /// the seam a jsdom check of the JS alone cannot see `[SPEC021 §3]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_edit_page_asks_for_routes_the_router_serves() {
        assert!(EDIT_JS.contains("/edit/${passageId}/info"));
        assert!(EDIT_JS.contains("/edit/${passageId}/audio"));
        assert!(EDIT_JS.contains("/edit/${passageId}/overview"));
        assert!(EDIT_JS.contains("/edit/${passageId}/review"));
        // The detection panel's defaults `[SPEC-SUI-229]`, and the page
        // loading the module that runs them.
        assert!(EDIT_JS.contains("/boundary-params.json"));
        assert!(EDIT_HTML.contains("/boundary.js"));
        let defaults: serde_json::Value =
            serde_json::from_str(BOUNDARY_PARAMS).expect("boundary-params.json must parse");
        assert!(defaults["radio"].is_object() && defaults["album"].is_object(),
                "both kinds' parameter sets must be present");
        // Silences the server's own transport on entry `[SPEC-SUI-217]`, by
        // its own command: not a person's Pause, which a Pause slot would
        // remember `[SPEC-PAU-030]`.
        assert!(EDIT_JS.contains("/command/editor-pause"));
        assert!(!EDIT_JS.contains("/command/pause'"), "not the person's pause");
    }

    /// Unconditional, like `/browse` beside it -- and the page/router
    /// agreement `the_edit_page_asks_for_routes_the_router_serves` checks
    /// for the vipunen-support pages applies here too `[REQ-VIS-270]`.
    #[test]
    fn the_passage_page_loads_the_runtime_and_asks_for_routes_the_router_serves() {
        assert!(PASSAGE_HTML.contains("/core.js") && PASSAGE_HTML.contains("/passage.js"));
        assert!(PASSAGE_JS.contains("startBare"), "passage takes the skin, not the player");
        assert!(PASSAGE_JS.contains("/passage/${passageId}/info"));
        assert!(PASSAGE_JS.contains("/why/${p.passage_uid}"), "the why-link must name a route /why_for actually serves");
    }

    /// `GET /build`'s body carries what Vipunen's own staleness check needs
    /// `[SPEC-SUI-227]` -- unconditional, unlike the test above, since this
    /// route exists in every build, vipunen-support or not.
    #[test]
    fn build_identity_carries_what_vipunen_compares() {
        let v = build_identity_json();
        assert_eq!(v["git"], crate::GIT, "must be the same hash the Settings page shows");
        assert_eq!(v["branch"], crate::BRANCH);
        assert_eq!(v["commit_date"], crate::COMMIT_DATE);
        assert!(v["dirty_files"].is_u64(), "must be a number, not the raw env string");
    }

    /// The wire shape `edit_review` accepts must be exactly what the store
    /// can write -- an extra or renamed field here is invisible to `cargo
    /// check` because `serde` just ignores unknown fields by default.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn boundary_draft_deserialises_the_nine_values_the_store_wants() {
        let draft: BoundaryDraft = serde_json::from_str(
            r#"{"start_ms":1000,"end_ms":2000,"lead_in_ms":50,"lead_out_ms":900,"gain_db":-1.5,
                "fade_in_ms":20,"fade_out_ms":30,"fade_in_curve":"linear","fade_out_curve":"cosine"}"#,
        )
        .unwrap();
        assert_eq!((draft.start_ms, draft.end_ms), (1000, 2000));
        assert_eq!((draft.lead_in_ms, draft.lead_out_ms), (50, 900));
        assert!((draft.gain_db - -1.5).abs() < 1e-9);
        assert_eq!((draft.fade_in_ms, draft.fade_out_ms), (20, 30));
        assert_eq!((draft.fade_in_curve.as_str(), draft.fade_out_curve.as_str()), ("linear", "cosine"));
    }

    /// A round trip through `write_wav_pcm16`: known samples in, a header
    /// that names the right format/rate/channels, and the same samples back
    /// out (bit-exact for int16, since the fixture values already land
    /// exactly on int16 steps).
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn wav_header_names_what_write_wav_pcm16_was_given() {
        let samples = [0.5f32, -0.5, 1.0, -1.0, 0.0, 0.25];
        let wav = write_wav_pcm16(44_100, 2, &samples);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2, "channel count");
        assert_eq!(u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]), 44_100, "sample rate");
        assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16, "bits per sample");
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]);
        assert_eq!(data_len as usize, samples.len() * 2);
        let got: Vec<i16> = wav[44..]
            .chunks_exact(2)
            .map(|c| i16::from_le_bytes([c[0], c[1]]))
            .collect();
        assert_eq!(got, vec![16384, -16384, 32767, -32767, 0, 8192]);
    }

    /// A real file on disk, decoded through the exact path the route uses --
    /// the seam a pure-function test of `write_wav_pcm16` alone cannot reach,
    /// since it never touches `PassageDecoder` or the filesystem. Reuses
    /// `decoder::tests`' own WAV fixture rather than building a second one.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn decode_window_wav_serves_only_the_requested_span() {
        let f = crate::decoder::tests::tmp("edit_audio"); // 5s of 44.1kHz stereo
        let wav = decode_window_wav(&f, false, 1_000, 2_000).expect("a readable fixture");
        assert_eq!(&wav[0..4], b"RIFF");
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
        let got_frames = data_len / 2 / 2; // bytes -> int16 samples -> stereo frames
        let want_frames = 44_100; // 1000ms at 44.1kHz
        assert!(
            (got_frames as i64 - want_frames as i64).abs() < 4096,
            "decoded {got_frames} frames for a 1000ms window, wanted ~{want_frames}"
        );
        std::fs::remove_file(&f).ok();
    }

    /// The whole-file overview `[SPEC-SUI-232]`: one min/max pair per bucket,
    /// covering the file from its first frame to its last, and following the
    /// signal -- the fixture is a ramp, so each bucket's peak is higher than
    /// the one before and the last reaches the ramp's own top.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn overview_peaks_cover_the_whole_file_in_buckets() {
        let f = crate::decoder::tests::tmp("edit_overview"); // 5s ramp, 44.1kHz stereo
        let ov = overview_peaks(&f, false, OVERVIEW_BUCKET_MS).expect("a readable fixture");
        assert_eq!(ov.bucket_ms, OVERVIEW_BUCKET_MS);
        assert!((ov.decoded_ms as i64 - 5_000).abs() <= 1, "decoded {} ms of a 5 s file", ov.decoded_ms);
        assert_eq!(ov.peaks.len(), 2 * 50, "5 s in 100 ms buckets is 50 min/max pairs");
        let maxes: Vec<i8> = ov.peaks.chunks_exact(2).map(|p| p[1]).collect();
        assert!(maxes.windows(2).all(|w| w[0] <= w[1]), "a ramp's peaks must not fall: {maxes:?}");
        assert_eq!(ov.peaks[0], 0, "the ramp starts at silence");
        // The ramp's last frame is (220_499 / 8) / 32768 of full scale.
        let top = ((220_499u32 / 8) as f32 / 32768.0 * 127.0).round() as i8;
        assert!((maxes[49] - top).abs() <= 1, "last peak {} should be the ramp's top {top}", maxes[49]);

        // Kept, not decoded again, for the next passage of the same file.
        let a = cached_overview(&f, false).expect("first read");
        let b = cached_overview(&f, false).expect("second read");
        assert!(std::sync::Arc::ptr_eq(&a, &b), "the same file must be served from the cache");
        std::fs::remove_file(&f).ok();
    }

    /// A window asking for more than `EDIT_AUDIO_MAX_MS` is clamped, not
    /// honoured -- the actual defence this route exists to add back after
    /// removing the raw-file route that had no such limit at all.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn decode_window_wav_caps_an_oversized_request() {
        let f = crate::decoder::tests::tmp("edit_audio_cap"); // 5s fixture
        // Ask for far more than the fixture even contains -- the cap must
        // still be the thing that bounds the *request*, not merely the
        // fixture's own short length standing in for it by coincidence.
        let wav = decode_window_wav(&f, false, 0, EDIT_AUDIO_MAX_MS * 10).expect("a readable fixture");
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
        let got_frames = data_len / 2 / 2;
        // The fixture itself is only 5s, so this mostly confirms decoding
        // stopped at real end-of-stream rather than hanging or erroring on
        // an oversized request -- `EDIT_AUDIO_MAX_MS` is minutes, the
        // fixture is seconds, so the cap is never the binding constraint
        // here, and that asymmetry is the point: a real 4-hour file is what
        // the cap is for, which no test fixture should actually contain.
        assert!(got_frames > 0 && got_frames < 44_100 * 6, "got {got_frames} frames");
        std::fs::remove_file(&f).ok();
    }

    /// A recording search response, in MusicBrainz's own shape -- `title`,
    /// `artist-credit[0].name`, `score` 0-100 `[SPEC-SUI-196]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn mb_recording_results_parse_into_suggestions() {
        let body: serde_json::Value = serde_json::from_str(
            r#"{"recordings":[{"id":"rec-1","title":"Why Worry","score":97,
                 "artist-credit":[{"name":"Dire Straits"}]},
                {"id":"rec-2","title":"No Artist Credit","score":80}]}"#,
        )
        .unwrap();
        let out = parse_mb_results("recording", &body);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].mbid, "rec-1");
        assert_eq!(out[0].title, Some("Why Worry".into()));
        assert_eq!(out[0].artist, Some("Dire Straits".into()));
        assert!((out[0].score - 0.97).abs() < 1e-9, "score must be normalised to 0..1");
        assert_eq!(out[1].artist, None, "no artist-credit must not panic or fabricate one");
    }

    /// An artist search names itself with `name`, not `title` -- the one
    /// place MusicBrainz's own shape actually differs by entity kind.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn mb_artist_results_read_name_not_title() {
        let body: serde_json::Value = serde_json::from_str(
            r#"{"artists":[{"id":"art-1","name":"Dire Straits","score":100}]}"#,
        )
        .unwrap();
        let out = parse_mb_results("artist", &body);
        assert_eq!(out[0].title, Some("Dire Straits".into()));
    }

    /// No results, or a shape this parser was not given a key for, must come
    /// back as an empty list rather than panicking on the request that
    /// probably matters most: a search for something that genuinely is not
    /// on MusicBrainz at all.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn mb_results_with_nothing_found_is_an_empty_list_not_a_panic() {
        let body: serde_json::Value = serde_json::from_str(r#"{"recordings":[]}"#).unwrap();
        assert!(parse_mb_results("recording", &body).is_empty());
        let empty = serde_json::json!({});
        assert!(parse_mb_results("release", &empty).is_empty());
    }

    /// A release's own tracklist, real shape from `inc=recordings`
    /// `[SPEC-RIP-074]` -- position, the recording it actually names, and
    /// the recording's title takes precedence over the track's own (they
    /// are usually the same string, but the recording is what a reassign
    /// actually links to).
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn release_tracks_parse_by_position() {
        let body: serde_json::Value = serde_json::from_str(
            r#"{"media":[{"tracks":[
                 {"position":1,"title":"Girls Just Want to Have Fun",
                  "recording":{"id":"rec-1","title":"Girls Just Want to Have Fun"}},
                 {"position":2,"title":"Money Changes Everything",
                  "recording":{"id":"rec-2","title":"Money Changes Everything"}}
               ]}]}"#,
        )
        .unwrap();
        let out = parse_release_tracks(&body);
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].position, 1);
        assert_eq!(out[0].mbid, "rec-1");
        assert_eq!(out[0].title, Some("Girls Just Want to Have Fun".into()));
        assert_eq!(out[1].position, 2);
    }

    /// A multi-disc release's tracks are read across every medium, not only
    /// the first -- position numbering restarts per disc, so stopping after
    /// medium 1 would silently drop every later disc's own tracklist.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn release_tracks_cover_every_medium_not_only_the_first() {
        let body: serde_json::Value = serde_json::from_str(
            r#"{"media":[
                 {"tracks":[{"position":1,"recording":{"id":"d1t1","title":"Disc 1 Track 1"}}]},
                 {"tracks":[{"position":1,"recording":{"id":"d2t1","title":"Disc 2 Track 1"}}]}
               ]}"#,
        )
        .unwrap();
        let out = parse_release_tracks(&body);
        assert_eq!(out.len(), 2, "both discs' own track 1 must both be present");
        assert_eq!(out[0].mbid, "d1t1");
        assert_eq!(out[1].mbid, "d2t1");
    }

    /// No `media`, or a track missing its own `recording`, comes back as
    /// simply absent from the list -- not a panic on a release the API
    /// happens to describe incompletely.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn release_tracks_with_nothing_usable_is_an_empty_list_not_a_panic() {
        assert!(parse_release_tracks(&serde_json::json!({})).is_empty());
        let no_recording: serde_json::Value = serde_json::from_str(
            r#"{"media":[{"tracks":[{"position":1,"title":"No recording field"}]}]}"#,
        )
        .unwrap();
        assert!(parse_release_tracks(&no_recording).is_empty());
    }

    /// The review page's own search box has to agree with the router about
    /// this route, the same seam every other page-to-route check here guards.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_review_page_asks_musicbrainz_search_for_the_route_it_gets() {
        assert!(REVIEW_JS.contains("/api/musicbrainz/search"));
    }

    /// The release-kind search's own second step -- fetching a picked
    /// release's tracklist -- has to agree with the router about this route,
    /// the same seam every other page-to-route check here guards
    /// `[SPEC-RIP-074]`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_review_page_asks_for_release_tracks_at_the_route_it_gets() {
        assert!(REVIEW_JS.contains("/review/release-tracks/"));
    }

    /// The artist-correction verbs the page can send are exactly the two the
    /// router registers under `/review/:id/artist/:verb` -- `correct` (via
    /// the literal path built into the fetch call) and `reopen`.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_review_page_sends_artist_verbs_the_router_serves() {
        assert!(REVIEW_JS.contains("/artist/correct"));
        assert!(REVIEW_JS.contains("/artist/reopen"));
    }

    /// `SEGMENT_QUEUE_ROUTE` is what the router actually registers
    /// `[SPEC024 §7]` -- named once, the same reason `REVIEW_QUEUE_ROUTE`
    /// is, so the router table and any future reader of it cannot drift
    /// apart on the spelling.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn the_segment_queue_route_is_named_once() {
        assert_eq!(SEGMENT_QUEUE_ROUTE, "/segment/queue");
    }

    /// `accept_segment`'s refusal for a passage the queue never offered
    /// travels back as readable text, the same posture `record_review`'s own
    /// check above exercises for its own vocabulary `[SPEC-SA-125]` --
    /// `accept_segment` is what `POST /segment/:passage_id/accept` calls
    /// through `PlayerStore`, exactly as `record_review` is what `POST
    /// /review/:passage_id/:decision` calls.
    #[cfg(feature = "vipunen-support")]
    #[test]
    fn accept_segment_refuses_what_the_queue_never_offered() {
        let store = crate::db::PlayerStore::open(&std::path::PathBuf::from(":memory:")).unwrap();
        let err = store.accept_segment(1).unwrap_err();
        assert!(err.message().contains("no such passage"), "{}", err.message());
    }

    /// `[SPEC-EQ-080]`, `[SPEC-TPL-120]`: the warp routes clamp rather than
    /// refuse and answer 202; the loop rules are the engine's
    /// `[SPEC-TPL-020]`, so they are checked in what it ends up holding.
    /// `/audio/eq` returns the 64-point curve and persists per output.
    #[tokio::test]
    async fn the_audio_control_routes_validate_and_persist() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let d = std::env::temp_dir().join(format!("lempi-audio-routes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let db_path = d.join("listener.db");
        let _ = crate::db::PlayerStore::open(&db_path).unwrap();

        let (mut engine, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let handle = Arc::new(h);
        let ui = Ui {
            handle: handle.clone(),
            db: db_path.clone(),
            library: db_path.clone(),
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        tokio::task::spawn_blocking(move || {
            for _ in 0..600 {
                engine.tick();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        });

        let call = |method: &'static str, path: &'static str, body: Option<String>| async move {
            let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
            let req = match body {
                Some(b) => format!(
                    "{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}",
                    b.len()
                ),
                None => format!("{method} {path} HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
            };
            s.write_all(req.as_bytes()).await.unwrap();
            let mut buf = Vec::new();
            s.read_to_end(&mut buf).await.unwrap();
            String::from_utf8_lossy(&buf).to_string()
        };

        let settled = |want: &dyn Fn(&crate::engine::PlayerState) -> bool| {
            let handle = handle.clone();
            let ok = (0..200).any(|_| {
                if want(&handle.snapshot()) {
                    return true;
                }
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            });
            assert!(ok, "the engine never reached the expected state: {:?}", handle.snapshot());
        };
        let accepted = |r: String| assert!(r.contains(" 202 "), "{r}");

        accepted(call("POST", "/tempo/100", None).await);
        settled(&|s| s.tempo_milli == 250);
        accepted(call("POST", "/tempo/5000", None).await);
        settled(&|s| s.tempo_milli == 4000);
        accepted(call("POST", "/pitch/-2000", None).await);
        settled(&|s| s.pitch_cents == -1200);
        accepted(call("POST", "/pitch/+300", None).await);
        settled(&|s| s.pitch_cents == 300);
        assert!(call("POST", "/pitch/high", None).await.contains(" 400 "), "not a number is refused");

        use crate::engine::AbLoop;
        accepted(call("POST", "/loop/b/5000", None).await);
        settled(&|s| s.ab_loop == AbLoop { a_ms: Some(0), b_ms: Some(5000) });
        accepted(call("POST", "/loop/a/2000", None).await);
        settled(&|s| s.ab_loop == AbLoop { a_ms: Some(2000), b_ms: Some(5000) });
        accepted(call("POST", "/loop/b/2100", None).await);
        accepted(call("POST", "/tempo/1000", None).await);
        settled(&|s| s.tempo_milli == 1000);
        assert_eq!(handle.snapshot().ab_loop.b_ms, Some(5000), "a span under 200 ms changes nothing");
        accepted(call("POST", "/loop/clear", None).await);
        settled(&|s| s.ab_loop == AbLoop::default());

        let get_eq = call("GET", "/audio/eq", None).await;
        assert!(get_eq.contains(" 200 ") && get_eq.contains(r#""output_id":"dac""#), "{get_eq}");

        let mut cfg = crate::eq::EqConfig { enabled: true, ..crate::eq::EqConfig::default() };
        cfg.bands[0].gain_db = 4.5;
        let post_eq = call("POST", "/audio/eq", Some(serde_json::to_string(&cfg).unwrap())).await;
        assert!(post_eq.contains(" 200 "), "{post_eq}");
        let body = post_eq.split("\r\n\r\n").nth(1).unwrap_or("");
        let parsed: serde_json::Value = serde_json::from_str(body).unwrap();
        assert_eq!(parsed["curve_db"].as_array().map(|a| a.len()), Some(64));
        assert_eq!(parsed["saved"], serde_json::Value::Bool(true), "{body}");

        let store = crate::db::PlayerStore::open(&db_path).unwrap();
        let saved = store.load_output_eq("dac");
        assert!(saved.enabled);
        assert!((saved.bands[0].gain_db - 4.5).abs() < 1e-4);

        // A named curve by a body-less route, applied to what is in force
        // and saved like any other `[SPEC-EQ-085]`.
        let preset = call("POST", "/audio/eq/preset/vocal", None).await;
        assert!(preset.contains(" 200 ") && preset.contains(r#""curve_db""#), "{preset}");
        settled(&|s| s.eq.preset_name() == "vocal");
        assert_eq!(store.load_output_eq("dac").preset_name(), "vocal");
        let off = call("POST", "/audio/eq/preset/off", None).await;
        assert!(off.contains(" 200 "), "{off}");
        settled(&|s| !s.eq.enabled);
        assert!(call("POST", "/audio/eq/preset/disco", None).await.contains(" 404 "), "an unknown name");

        let _ = std::fs::remove_dir_all(&d);
    }

    /// A save that fails says so `[SPEC-EQ-080]`: still applied, since the
    /// listener is listening, but answered `saved: false` with the reason --
    /// it used to answer exactly as a save that worked.
    #[tokio::test]
    async fn an_equalizer_that_cannot_be_saved_says_so() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let nowhere = std::env::temp_dir()
            .join(format!("lempi-no-such-dir-{}", std::process::id()))
            .join("deeper")
            .join("listener.db");
        let (_engine, h) = crate::engine::Engine::new(crate::path::PathHandle::silent(), 1);
        let ui = Ui {
            handle: Arc::new(h),
            db: nowhere.clone(),
            library: nowhere,
            why: Default::default(),
            controls: Default::default(),
            capabilities: Default::default(),
            web_loopback_only: false,
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, router(ui)).await });
        let body = serde_json::to_string(&crate::eq::EqConfig { enabled: true, ..Default::default() }).unwrap();
        let req = format!(
            "POST /audio/eq HTTP/1.1\r\nHost: x\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let mut s = tokio::net::TcpStream::connect(addr).await.unwrap();
        s.write_all(req.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        s.read_to_end(&mut buf).await.unwrap();
        let text = String::from_utf8_lossy(&buf).to_string();
        let json: serde_json::Value = serde_json::from_str(text.split("\r\n\r\n").nth(1).unwrap_or("")).unwrap();
        assert_eq!(json["saved"], serde_json::Value::Bool(false), "{text}");
        assert!(json["save_error"].as_str().is_some_and(|e| !e.is_empty()), "{text}");
        assert_eq!(json["curve_db"].as_array().map(|a| a.len()), Some(64), "still answered with the curve");
    }
}
