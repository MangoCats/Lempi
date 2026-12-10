//! Starting and replenishing a listening session.
//!
//! Every binary that plays from the library needs the same three things: the
//! library open, the resume point recovered, and the queue kept full. Written
//! once here so `station` and `lempi` cannot drift apart on what "start
//! playing" means — they differ only in whether a browser is watching.
#![deny(clippy::print_stdout, clippy::print_stderr)]

use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

use crate::db::{DbError, Library, PlayerStore};
use crate::director::library::{Director, Explanation, QueuedNote, Rng};
use crate::engine::Engine;
use crate::playback::{Outcome, Playback};
use crate::switch::Progress;

/// What the next pick follows, for flow `[SPEC-DIR-160]`: the last passage
/// already queued, or, with nothing queued, the one on air.
///
/// The queue empties at every admission when the depth is 1 -- a setting the
/// panel allows -- and after a person clears it by hand. Taking the tail from
/// the queue alone left every such pick with nothing to follow, so at depth 1
/// flow never applied at all. Only the very first pick of a session, with
/// nothing on air either, has no flow order.
fn flow_tail(chosen: &[i64], sounding: Option<i64>) -> Option<i64> {
    chosen.last().copied().or(sounding)
}

/// A programme's slots as the pickers offer them: `(id, name, "HH:MM")`.
fn picker_slots(p: &crate::director::programme::Programme) -> Vec<(i64, String, String)> {
    p.slots()
        .iter()
        .map(|s| (s.id, s.name.clone(), format!("{:02}:{:02}", s.start_minute / 60, s.start_minute % 60)))
        .collect()
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Why each recently chosen passage was chosen, shared with the web UI.
///
/// The engine thread writes, the server reads. Kept in memory rather than read
/// back from the database on every push: the answer is already in hand at the
/// moment of choosing, and a request path that re-queries for it would be a
/// second source of truth for the same fact.
pub type Explanations = Arc<Mutex<ExplanationLog>>;

/// What the Settings page asked of the UTC offset `[SPEC-DIR-183]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UtcOffsetRequest {
    /// Set it to this many minutes east of UTC, and hold it there.
    ByHand(i64),
    /// Release a hand-set offset and take the OS's, now.
    FromOs,
}

/// Programme selection, shared between the web thread and the engine thread.
///
/// The Director lives on the engine thread and is not `Sync`, so the browser
/// cannot reach it directly. It writes an intent here instead, and the engine
/// applies it on its next refill. One shared cell rather than another command
/// channel: the state is small, idempotent, and the browser needs to *read* it
/// back to show what is active.
#[derive(Default)]
pub struct Controls {
    /// The programme slot chosen by hand, overriding time of day until
    /// cleared `[SPEC-DIR-185]`.
    pub manual_slot: Option<i64>,
    /// This player's profanity tolerance `[SPEC-PTL-010]`, the same
    /// intent-cell pattern: the page writes it, the engine gives it to the
    /// Director on its next refill. `None` until read from the store, which
    /// the Director takes as its own default, 1.0.
    pub profanity_tolerance: Option<crate::director::frequency::ProfanityTolerance>,
    /// This player's Christmas reserve switch `[SPEC-XMR-080]`, the same
    /// intent cell. `None` until read from the store; the Director's own
    /// default is on.
    pub christmas_reserve: Option<bool>,
    /// This player's likeness switch `[SPEC-FDR-012]` and rank decay
    /// `[SPEC-DIR-208]`, the same intent cells. `None` until read from the
    /// store; the Director's own defaults are distance and 0.91.
    pub director_similarity: Option<crate::director::flavor::Similarity>,
    pub rank_decay: Option<f64>,
    /// The Pause slot holding this node now, its leader's while following
    /// `[SPEC-PAU-090]`; `None` while music plays. Set by the host loop each
    /// pass, for the snapshot a follower reads.
    pub pause_slot: Option<i64>,
    /// The Christmas ramp now, as the engine last resolved it on the
    /// listener's clock `[SPEC-XMR-020]`, for the page to show.
    pub christmas_ramp: f64,
    /// The programme's slots as `(id, name, start_time)`, for the browser to
    /// offer.
    pub slots: Vec<(i64, String, String)>,
    /// The slot actually in force, as the engine last resolved it.
    pub active_slot: Option<String>,
    /// Set when the page saved an edited programme `[SPEC-PGM-400]`: the
    /// engine takes its time slots on its next refill, the same intent-cell
    /// pattern as `reload_requested`.
    pub programme_changed: bool,
    /// The Settings page's ask of the UTC offset, taken by the engine on its
    /// next refill -- the same intent-cell pattern `[SPEC-DIR-183]`.
    pub utc_offset_request: Option<UtcOffsetRequest>,
    /// The offset in force, in minutes east of UTC, and whether it is held
    /// by hand; `None` until the engine has read it.
    pub utc_offset: Option<(i64, bool)>,
    /// Asks for a live Director rebuild, so music imported into the library
    /// becomes selectable without restarting the player `[IMPL-SUI-075]`.
    ///
    /// The same intent-cell pattern as `manual_slot`, and for the same
    /// reason: the Director is not `Sync`, so the browser cannot reach it.
    pub reload_requested: bool,
    /// Asks the next rebuild to recompute every recording's similar-song
    /// values, rather than only those new since the last time
    /// `[SPEC-SSD-020]`. Set beside `reload_requested`, which carries it.
    pub similar_recompute_requested: bool,
    /// What the rebuild is doing, for the browser to show. Set by the engine.
    pub reload_status: Option<String>,
    /// Which backend is sounding, for the browser to show `[SPEC-BK-025]`.
    /// `None` until the engine has said, which is a starting player rather than
    /// an absent one.
    pub backend: Option<String>,
    /// Whether a guest is attached at all. Without one the control is not
    /// offered, rather than offered and refused.
    pub guest_available: bool,
    /// Whether the side now sounding can move inside a passage
    /// `[REQ-VIS-225]`. Published from the live backend's own capabilities
    /// each pass, so it follows a switch rather than describing whichever
    /// side happened to start first `[SPEC-BK-040]`.
    pub can_seek: bool,
    /// Whether the side now sounding offers the 5-band parametric EQ
    /// `[SPEC-EQ-070]`.
    pub can_eq: bool,
    /// Whether the side now sounding offers real-time tempo and pitch
    /// controls `[SPEC-TPL-110]`.
    pub can_tempo_pitch: bool,
    /// Whether the side now sounding offers A-B loop controls
    /// `[SPEC-TPL-110]`.
    pub can_ab_loop: bool,
    /// What the guest *is* — "MPD at 127.0.0.1:6600" rather than "MPD". An
    /// option naming a category tells a listener nothing about whether the
    /// thing behind it is the one they are looking at.
    pub guest_name: Option<String>,
    /// A request to write cue sheets `[REQ-VIS-205]`, and what came of it.
    /// The intent-cell pattern again: generation touches the music folder and
    /// belongs on the engine thread, not in a request handler.
    pub cue_requested: Option<bool>,
    pub cue_status: Option<String>,
    /// The same for cover art `[REQ-VIS-210]`.
    pub covers_requested: Option<bool>,
    pub covers_status: Option<String>,
    /// The same for per-song lyrics `[REQ-VIS-215]`.
    pub lyrics_requested: Option<bool>,
    pub lyrics_status: Option<String>,
    /// The same for the sidecar beside the audio `[REQ-VIS-220]`.
    pub sidecar_requested: Option<bool>,
    pub sidecar_status: Option<String>,

    /// Where the listener asked to move to inside the current passage, in ms
    /// `[REQ-VIS-225]`.
    ///
    /// An intent cell rather than a command, because a command reaches the
    /// **local engine** and a seek has to reach whichever side is sounding.
    /// The engine channel would have moved Lempi's own playback while MPD
    /// carried on regardless.
    ///
    /// The passage, when the client named one, travels with it: the side
    /// that is sounding refuses a seek aimed at a passage that is no longer
    /// on air, rather than moving the next one (review O-01).
    pub seek_requested: Option<(Option<i64>, u64)>,

    /// Rew pressed `[SPEC-REW-010]`: the web route and the phone set it, and
    /// the playback thread takes it -- it alone holds the backend, and the
    /// history row has to be resolved against the library before the engine
    /// can be handed anything.
    pub rewind_requested: bool,
    /// Whether Rew can be pressed now, why not, and which history row it
    /// plays next `[SPEC-REW-060]`, `[SPEC-REW-070]`.
    pub rewind: crate::rewind::RewindView,

    /// A request to change sides. The same intent-cell pattern as
    /// `reload_requested`, and for the same reason: the backends are not `Sync`
    /// and the browser cannot reach them.
    pub switch_requested: Option<String>,
    /// What the last switch did, including what it could not carry
    /// `[SPEC-BK-045]`.
    pub switch_status: Option<String>,

    /// The Director's pool as `(eligible, total)`, refreshed on adoption.
    ///
    /// Here so a rebuild's effect is **observable** rather than asserted:
    /// importing music and reloading moves `total`, and without a number to
    /// look at "it reloaded" would be a claim with nothing behind it
    /// `[GDE-CHT-030]`.
    pub pool: Option<(usize, usize)>,
}

pub type SharedControls = Arc<Mutex<Controls>>;

/// A passage with less than this left is not carried across a handoff.
///
/// It would arrive with a second or two to run, and MPD stops a song seeked
/// past the end of its span outright `[SPEC-BK-055]`. Starting the incoming
/// side at the next passage is the better answer, and the report says so.
const TAIL_NOT_WORTH_CARRYING_MS: u64 = 2_000;

/// How long a handoff will wait for the incoming side to be heard.
///
/// MPD was measured at 14-27 ms `[SPEC-BK-055]`, so this is not a budget but
/// a backstop: a guest that has died should not hold the loop, and the ring
/// holds about 14 s, which is two orders of magnitude more than this.
const SOUNDING_WAIT_MS: u64 = 1_500;

/// What a seamless handoff did, in enough detail to say it honestly
/// `[PI3-API-030]`.
#[derive(Debug, Default)]
pub struct Handoff {
    pub carried: crate::switch::Carried,
    /// How the outgoing side stopped. `None` when there was nothing to stop
    /// because the session was already on the side asked for — which is not
    /// a fade and must not be reported as one `[PI3-API-030]`.
    pub stopped: Option<crate::switch::Stopped>,
    /// The passage that crossed mid-play, and the position it resumed at.
    /// `None` when nothing was sounding, or when too little was left of it.
    pub resumed: Option<(i64, u64)>,
    /// How long the incoming side took to become audible. `None` means it
    /// never did within the backstop, and the changeover had a gap.
    pub took_ms: Option<u64>,
}

/// How much queued audio must be in hand before a live Director rebuild starts
/// `[IMPL-SUI-075]`.
///
/// Measured by `dircheck` over 8,330 radio passages, 2026-09-12: **9.1-11.4 s
/// on the appliance**, against 11.3-12.1 s for the same library before the work
/// tier `[GDE-WRK-035]` added a third history map. The ranges overlap, so the
/// tier costs nothing measurable; a single cold run of either reaches 14 s.
/// Three minutes covers the slow case a dozen times over. The margin is not
/// really about time — the rebuild is off the audio path and cannot glitch a
/// note. It is about **I/O**, heavy SQLite reading from an SD card, and
/// starting it only when decode is well ahead keeps the two from contending
/// for the same card.
///
/// **Two numbers were wrong here before, the same way.** 9.86 s was measured on
/// a smaller library and then read as a baseline for a much later change. Its
/// replacement, "12.9 s against 11.5 s", compared two single cold runs taken at
/// different times and reported their difference as a 1.4 s cost. Only
/// interleaved repeats of both binaries, sharing cache state, showed the
/// spread between runs to be larger than the difference between versions
/// `[GOV-SRC-020]`. One sample off an SD card is an anecdote.
///
/// The default depth of five passages holds far more than this, so in ordinary
/// running the rebuild starts at once; the threshold bites only when the queue
/// is short, which is exactly when the Director is needed for something else.
pub const RELOAD_MIN_QUEUE_MS: u64 = 180_000;

/// Put the calling thread at the back of both queues `[PI3-FOUND-220]`.
///
/// The Director rebuild is the one piece of genuinely heavy work Lempi does
/// while audio is playing -- a flavor index over 8,330 radio passages, about
/// ten seconds of CPU and SD card on a Pi Zero 2W. `RELOAD_MIN_QUEUE_MS`
/// already decides *when* it may start, and decides it well; what neither it
/// nor anything else decided was how hard it should push once running. It ran
/// at the same priority as the thread feeding the speaker.
///
/// Measured on lempi02w: the rebuild pulls about 256 MB off the SD card at
/// ~15 MB/s while using half a core, and it used to leave no log line at all
/// to connect that to anything.
///
/// It was blamed at the time for stutters heard at 76 s, 89 s and 96 s after
/// power-up. **That attribution was withdrawn** -- those were the appliance's
/// antenna, not its scheduler `[PI3-FOUND-320]`. What survives is the direct
/// measurement rather than the story: with this thread stepped aside, a full
/// 10.3 s rebuild added exactly zero underruns (72,590 before, 72,590 after).
/// Keeping the largest non-audio consumer on the machine out of the way at the
/// moment audio starts is worth doing on its own evidence.
///
/// Both calls are per-**thread** on Linux despite their names: `PRIO_PROCESS`
/// and `IOPRIO_WHO_PROCESS` with a pid of `0` mean the calling thread. That is
/// exactly the granularity wanted -- the engine keeps everything it has, and
/// only the rebuild gives way. A process-wide `Nice=` in the unit file could
/// not express this, which is why it is here and not there.
#[cfg(target_os = "linux")]
pub fn step_aside() {
    // `IOPRIO_CLASS_IDLE` is 3, in the top three bits of the priority word:
    // the card is touched only when nothing else wants it. Failures are
    // ignored on purpose -- a rebuild that could not lower itself is still a
    // rebuild worth doing, and refusing to run would cost the listener their
    // programmes to protect a few seconds of audio.
    const IOPRIO_WHO_PROCESS: libc::c_long = 1;
    const IOPRIO_CLASS_IDLE: libc::c_long = 3;
    unsafe {
        libc::setpriority(libc::PRIO_PROCESS, 0, 10);
        libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, IOPRIO_CLASS_IDLE << 13);
    }
}

/// Nothing to do where the notion does not exist; the rebuild simply runs.
#[cfg(not(target_os = "linux"))]
pub fn step_aside() {}

/// Bounded on purpose. Only the queue and what is playing can be asked about,
/// so a handful is plenty and an unbounded map would grow for the life of the
/// process.
const KEEP_EXPLANATIONS: usize = 32;

/// How often the OS's UTC offset is asked again `[SPEC-DIR-180]`. A change of
/// daylight saving time is then at most this late, which is well inside any
/// programme's own length; asking costs a syscall and one small read.
const UTC_RESYNC: std::time::Duration = std::time::Duration::from_secs(3600);

/// How long a marked passage may be neither queued nor sounding, with no word
/// of what became of it, before its mark is settled as a play. Every backend
/// says within a tick or two; this bounds a path that never does.
const NOTE_GRACE: std::time::Duration = std::time::Duration::from_secs(120);

/// How long selection rests after finding nothing it may play.
const FALLBACK_REST: std::time::Duration = std::time::Duration::from_secs(30);

/// The marks the Director holds for one passage, oldest first -- a person may
/// queue one passage twice -- and since when it has been out of sight.
#[derive(Default)]
struct Marks {
    notes: VecDeque<QueuedNote>,
    unseen_since: Option<std::time::Instant>,
}

#[derive(Default)]
pub struct ExplanationLog {
    by_passage: HashMap<i64, Explanation>,
    order: VecDeque<i64>,
}

impl ExplanationLog {
    pub fn get(&self, passage_id: i64) -> Option<&Explanation> {
        self.by_passage.get(&passage_id)
    }
    fn insert(&mut self, why: Explanation) {
        let id = why.passage_id;
        if self.by_passage.insert(id, why).is_none() {
            self.order.push_back(id);
        }
        while self.order.len() > KEEP_EXPLANATIONS {
            if let Some(old) = self.order.pop_front() {
                self.by_passage.remove(&old);
            }
        }
    }
}

pub struct Session {
    pub lib: Library,
    store: Option<PlayerStore>,
    /// Where the saved passage left off, if there was one `[REQ-AUD-140]`.
    pub resume_ms: u64,
    resume_id: Option<i64>,
    /// Was it playing when it last stopped? `[PI5-PWR-030]`
    resume_playing: bool,
    /// The same, whether or not a passage was saved with it: a start that died
    /// before saving one still stopped playing, and that is what the crash-loop
    /// guard asks `[SPEC-DIR-240]`. `resume_playing` alone decides whether to
    /// play on.
    stopped_playing: bool,
    depth: usize,
    director: Option<Director>,
    rng: Rng,
    /// A second connection, because `prime` hands the resume store to the
    /// engine. Two handles on one SQLite file is the cheaper answer than
    /// sharing one across a thread boundary for a write this rare.
    decisions: Option<PlayerStore>,
    explanations: Explanations,
    controls: SharedControls,
    /// The Director's mark on each passage coming, held until the backend says
    /// what became of it `[REQ-PD-112]`: played, and the mark stays; declined,
    /// dropped or lost, and it is taken back -- a rejection earns no mark
    /// `[SPEC-PLAY-050]`. Bounded by the queue and `NOTE_GRACE`.
    notes: HashMap<i64, Marks>,
    /// The listener-side file, so a rebuild can open its own connection
    /// `[IMPL-SUI-075]`. A path rather than a shared handle, for the reason
    /// `Ui` keeps one: `rusqlite`'s `Connection` is not `Sync`.
    db: std::path::PathBuf,
    /// The catalog-side file. Every installation is split
    /// `[IMPL-DBSPLIT-025]`, so this differs from `db` except in a test fixture
    /// that holds both halves in one file; carried separately here for the
    /// same reason `db` is -- the rebuild thread needs both to reopen
    /// `Library::open_split`, not just one.
    library: std::path::PathBuf,
    /// A rebuild in flight. `Director` is `Send`, asserted at compile time in
    /// `dircheck`, so it is built on its own thread and handed back here —
    /// the running one keeps answering selections throughout, and there is
    /// never a window with none.
    rebuild: Option<std::sync::mpsc::Receiver<Result<Box<Director>, String>>>,
    /// The queue as last written to `player_queue` `[SPEC-DIR-225]`, so a
    /// refill that changed nothing does not write. Empty at open rather than
    /// primed from the database: the first refill then reconciles whatever
    /// the restore could not rebuild, instead of leaving the table naming
    /// passages that are not queued.
    saved_queue: Vec<i64>,
    /// The random-refill failure being repeated, and how many times. Refill
    /// runs every tick, so a query that cannot succeed -- a catalogue missing
    /// a column, measured 2026-09-26 on the phone spike -- wrote the same line
    /// **1,724 times in about twenty seconds**. Said once, again only if the
    /// message changes, and once more with the count when it clears.
    refill_failing: Option<(String, u64)>,
    /// Until when selection rests after finding nothing -- the Director's,
    /// even with rotation set aside, or the no-Director fallback's -- or after
    /// the fallback failed: each is a pass over the whole pool, and refill
    /// runs on every tick.
    fallback_rest: Option<std::time::Instant>,
    /// When the OS's UTC offset was last read `[SPEC-DIR-180]`; see
    /// `resync_utc_offset`.
    utc_synced: std::time::Instant,
    /// Whether `Controls::utc_offset` has been filled since start.
    utc_published: bool,
    /// What was heard while a Director was being built -- plays and
    /// rejections -- replayed into it when it lands `[REQ-PD-112]`. The build
    /// reads the history once, early; a skip after that read reached only the
    /// Director it replaced, and the new one would offer the skipped song
    /// again for the whole of its window. Plays are kept for the same reason.
    heard: Vec<Heard>,
    /// Whether what is heard reaches the history, so that a build reads it.
    /// True for the player. A session that writes nothing -- a follower run
    /// without `--write` -- keeps everything it hears, since no build will
    /// ever read it otherwise.
    history_written: bool,
    /// Passages finished or skipped this session, for the Rewind pointer
    /// `[SPEC-REW-030]`.
    departures: u64,
    /// The player's, or a follower's beside it `[SPEC-DIR-109]`.
    role: Role,
    /// What a follower last read of the listener file.
    followed: Followed,
}

/// One thing heard, for a Director built since to be told again.
#[derive(Debug, Clone)]
enum Heard {
    Played { passage: i64, at: i64 },
    Rejected { kind: crate::db::Rejection, mbid: String, at: i64 },
}

/// The most a session that writes nothing keeps of what it heard: weeks of
/// listening, and bounded however long it runs.
const HEARD_MAX: usize = 10_000;

/// Whose session this is, which decides what it may write `[SPEC-DIR-109]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    /// The player: the listener file is its own to keep.
    Player,
    /// Another process beside the player on the same listener file --
    /// `mpd_direct` driving MPD. It follows what the player changes there, and
    /// leaves alone everything the player keeps: the remembered queue, which
    /// is the player's queue and not MPD's, and the rebuild stamp, which it
    /// reads and would otherwise answer itself. With `write`, it records plays,
    /// rejections and decisions, and keeps the offset in line with the OS as
    /// the player does; without, it writes nothing it chooses or hears.
    Follower { write: bool },
}

impl Role {
    /// Whether it records what it chooses and what is heard, and asks the OS
    /// for the offset.
    fn writes(self) -> bool {
        matches!(self, Role::Player | Role::Follower { write: true })
    }
}

/// How often a follower reads the listener file for what the player changed.
const FOLLOW_EVERY: std::time::Duration = std::time::Duration::from_secs(5);

/// What a follower last read of the listener file `[SPEC-DIR-109]`.
#[derive(Default)]
struct Followed {
    at: Option<std::time::Instant>,
    /// When the player last started a rebuild.
    rebuilt_at: Option<String>,
    /// The slots and seeds, as one comparable string.
    programme: String,
    /// The suppression windows as the listener has them.
    windows: Option<(u64, u64)>,
}

impl Session {
    /// `depth` is how many passages to keep queued ahead. `library` is the
    /// catalog-side file -- equal to `db` only in a single-file test fixture;
    /// every installation is split `[IMPL-DBSPLIT-025]`.
    pub fn open(db: &Path, library: &Path, depth: usize) -> Result<Self, DbError> {
        Self::open_as(db, library, depth, Role::Player)
    }

    /// A session beside the player rather than the player's own
    /// `[SPEC-DIR-109]`: see [`Role::Follower`].
    pub fn open_follower(db: &Path, library: &Path, depth: usize, write: bool) -> Result<Self, DbError> {
        let mut s = Self::open_as(db, library, depth, Role::Follower { write })?;
        // What the player has done before this started is what the first
        // build reads; only a change after it is one to follow.
        if let Some(store) = s.decisions.as_ref() {
            s.followed.rebuilt_at = store.director_rebuilt_at();
            s.followed.programme = store.programme_signature();
        }
        Ok(s)
    }

    fn open_as(db: &Path, library: &Path, depth: usize, role: Role) -> Result<Self, DbError> {
        // **`[PI3-FOUND-210]` The phases are timed because guessing at them
        // cost a whole evening.** Measured on lempi02w: nineteen seconds pass
        // inside this function before the audio device is even opened, and
        // not one instrument on the appliance could say which statement spent
        // them. Four separate plausible culprits were proposed and measured
        // away first -- the Director build (already deferred, below), the tag
        // scan (a no-op once `file_tags` is complete), `count_radio` (82 ms),
        // and PipeWire xruns (zero). Boot-to-audio is a headline number for a
        // machine whose power switch is the speaker's own, so the phases that
        // make it up are now reported at startup rather than reconstructed
        // from a journal afterwards.
        let started = std::time::Instant::now();
        let lib = Library::open_split(db, library)?;
        let after_lib = started.elapsed();
        // A resume point that cannot be opened is a first run, not a failure:
        // playback must never be blocked by the loss of a convenience.
        let store = PlayerStore::open_split(db, library)
            .map_err(|e| tracing::warn!("resume state unavailable ({e}); continuing without it"))
            .ok();
        let after_store = started.elapsed();
        let saved = store.as_ref().and_then(|s| s.load().ok()).flatten();
        let after_load = started.elapsed();
        // The saved play state is carried, not discarded. It was read and
        // thrown away here for as long as the row has existed, which is why an
        // appliance that lost power came back silent even though it had been
        // playing `[PI5-PWR-030]`.
        let stopped_playing = saved.as_ref().is_some_and(|s| s.2);
        let (resume_id, resume_ms, resume_playing) = match saved {
            Some((Some(id), pos, playing)) => (Some(id), pos, playing),
            _ => (None, 0, false),
        };
        // Before the Director reads it, so a corrected offset takes effect on
        // this same startup rather than the next one `[REQ-VIS-255]`. Not a
        // follower that writes nothing: it reads the offset as stored.
        if let (Some(s), true) = (&store, role.writes()) {
            s.sync_utc_offset();
        }
        // Cumulative marks, differenced here, so each line is the cost of one
        // step rather than a running total the reader has to subtract.
        let after_utc = started.elapsed();
        tracing::info!(
            "session open: library {}ms, store {}ms, resume-load {}ms, utc-sync {}ms (total {}ms)",
            after_lib.as_millis(),
            (after_store - after_lib).as_millis(),
            (after_load - after_store).as_millis(),
            (after_utc - after_load).as_millis(),
            after_utc.as_millis(),
        );
        // The Director is not built here, synchronously -- loading its
        // flavor index over 8,330 radio passages measures ~10s on this
        // appliance `[IMPL-SUI-075]`'s own recorded figure, and a resumed
        // passage is already known: it needs no selection at all to start
        // playing. `reload_requested` below asks for the *same* background
        // build `tend_rebuild` already runs for a live `/library/reload`,
        // through the *same* queue-depth gate `[IMPL-SUI-075]` already
        // reasons about for exactly this SD-card-contention concern --
        // cold start has no queued audio yet either, so it is the right
        // gate to reuse, not a new one to invent. Until it adopts, a refill
        // that finds the queue short is served by the no-Director fallback,
        // `Library::fallback_radio` -- every rule but rotation, without the
        // listener's per-recording dials or character shaping. `prime`
        // restores the remembered queue first so that an ordinary start never
        // reaches it.
        let controls = SharedControls::default();
        if let Ok(mut c) = controls.lock() {
            c.reload_requested = true;
            // Restored here, not left to default to `None` (time of day):
            // an appliance with no realtime clock and no at-home relevance
            // to a truck's driving hours must never fall back to schedule-
            // based selection, only ever to whatever was chosen last
            // `[SPEC-DIR-185]`. `active()`'s own stale-id fallback already
            // handles a program that no longer exists, so this is safe to
            // set blind, before the Director that would validate it exists.
            c.manual_slot = store.as_ref().and_then(|s| s.load_manual_slot());
            // Before the Director, for the same reason: the fill that serves
            // until it lands obeys the stored value too `[SPEC-PTL-080]`.
            c.profanity_tolerance = store.as_ref().map(|s| s.load_profanity_tolerance());
            c.christmas_reserve = store.as_ref().map(|s| s.load_christmas_reserve());
            c.director_similarity = store.as_ref().map(|s| s.load_director_similarity());
            c.rank_decay = store.as_ref().map(|s| s.load_rank_decay());
            // The slots too, from the store, so one can be held before the
            // Director lands `[SPEC-DIR-185]`: `POST /programme/slot/:id`
            // checks this list, and it was filled only from a Director, so
            // for the 10-15 s of the first build every hold was refused --
            // lempiplay3's buttons, pressed as it starts, among them.
            if let Some(p) = store.as_ref().and_then(|s| s.load_programme().ok()) {
                c.slots = picker_slots(&p);
            }
        }
        Ok(Self {
            lib,
            store,
            resume_ms,
            resume_id,
            stopped_playing,
            resume_playing,
            depth,
            director: None,
            rng: Rng::from_clock(),
            decisions: PlayerStore::open_split(db, library).ok(),
            explanations: Explanations::default(),
            controls,
            notes: HashMap::new(),
            db: db.to_path_buf(),
            library: library.to_path_buf(),
            rebuild: None,
            saved_queue: Vec::new(),
            refill_failing: None,
            fallback_rest: None,
            // `open` has just synced it, above.
            utc_synced: std::time::Instant::now(),
            utc_published: false,
            heard: Vec::new(),
            history_written: role.writes(),
            departures: 0,
            role,
            followed: Followed::default(),
        })
    }

    /// Build the Director now, rather than on its own thread at the first
    /// refill: for a program that has nothing to play until it has one.
    pub fn build_director_now(&mut self) -> Result<(), DbError> {
        self.director = Some(self.lib.director()?);
        if let Ok(mut c) = self.controls.lock() {
            c.reload_requested = false;
        }
        self.publish_pool();
        Ok(())
    }

    /// Seed the roulette, so a run can be repeated `[REQ-PD-110]`.
    pub fn seed_rng(&mut self, seed: u64) {
        self.rng = Rng::seeded(seed);
    }

    /// A follower takes what the player changed in the listener file, every
    /// `FOLLOW_EVERY` `[SPEC-DIR-109]`: a rebuild the player started, a
    /// programme edit, the slot held by hand, the stored offset, the
    /// suppression windows. Each reaches it as the player's own controls
    /// reach the player, through the same cells, so nothing here selects.
    fn follow(&mut self) {
        if !matches!(self.role, Role::Follower { .. }) {
            return;
        }
        if self.followed.at.is_some_and(|t| t.elapsed() < FOLLOW_EVERY) {
            return;
        }
        self.followed.at = Some(std::time::Instant::now());
        let Some(s) = self.decisions.as_ref() else { return };
        let rebuilt_at = s.director_rebuilt_at();
        let programme = s.programme_signature();
        let held = s.load_manual_slot();
        let profanity = s.load_profanity_tolerance();
        let christmas = s.load_christmas_reserve();
        let similarity = s.load_director_similarity();
        let decay = s.load_rank_decay();
        let offset = s.stored_utc_offset();
        let windows = s.load_settings().map(|x| (x.skip_suppress_h, x.dequeue_suppress_h));
        if let Ok(mut c) = self.controls.lock() {
            // Asked once; a build already in flight takes it when it lands.
            if rebuilt_at != self.followed.rebuilt_at {
                c.reload_requested = true;
            }
            if programme != self.followed.programme {
                c.programme_changed = true;
            }
            c.manual_slot = held;
            // The player's tolerance, as its held slot `[SPEC-PTL-030]`.
            c.profanity_tolerance = Some(profanity);
            c.christmas_reserve = Some(christmas);
            c.director_similarity = Some(similarity);
            c.rank_decay = Some(decay);
        }
        self.followed.rebuilt_at = rebuilt_at;
        self.followed.programme = programme;
        if windows.is_some() {
            self.followed.windows = windows;
        }
        if let Some(o) = offset {
            self.give_director_utc_offset(o);
        }
    }

    /// Ask the OS for its UTC offset again, at most every `UTC_RESYNC`
    /// `[SPEC-DIR-180]`.
    ///
    /// The offset used to be read once, at start, so an appliance that stayed
    /// up across a change of daylight saving time chose every programme an hour
    /// off until something restarted it (review O-06, 2026-10-08).
    fn resync_utc_offset(&mut self) {
        // A request from the Settings page first, at once, rather than at the
        // next hourly resync `[SPEC-DIR-183]`.
        let asked = self.controls.lock().ok().and_then(|mut c| c.utc_offset_request.take());
        if let Some(req) = asked {
            let applied = self.decisions.as_ref().and_then(|s| match req {
                UtcOffsetRequest::ByHand(m) => s
                    .set_utc_offset_by_hand(m)
                    .map_err(|e| tracing::error!("utc offset by hand: {e}"))
                    .ok(),
                UtcOffsetRequest::FromOs => s.resync_utc_offset_from_os(),
            });
            tracing::info!("utc offset: {req:?} asked, {applied:?} in force");
            if let Some(offset) = applied {
                self.give_director_utc_offset(offset);
            }
            self.publish_utc_offset();
        }
        if !self.utc_published {
            self.publish_utc_offset();
        }
        if self.utc_synced.elapsed() < UTC_RESYNC {
            return;
        }
        self.utc_synced = std::time::Instant::now();
        self.apply_utc_offset();
    }

    /// Tell the Settings page what offset is in force and how it was set.
    fn publish_utc_offset(&mut self) {
        let Some(s) = self.decisions.as_ref() else { return };
        let shown = s.stored_utc_offset().map(|m| (m, s.utc_offset_by_hand()));
        if let Ok(mut c) = self.controls.lock() {
            c.utc_offset = shown;
            self.utc_published = true;
        }
    }

    /// Store what the OS says -- unless a person holds the offset by hand,
    /// when the store answers with theirs `[SPEC-DIR-183]` -- and give it to
    /// the Director in hand: a rebuild would read it from the store, but the
    /// running Director read it once, when it was built.
    fn apply_utc_offset(&mut self) {
        // A follower that writes nothing takes the offset as stored, which
        // `follow` already does; asking the OS would write it.
        if !self.role.writes() {
            return;
        }
        let Some(offset) = self.decisions.as_ref().and_then(|s| s.sync_utc_offset()) else {
            return;
        };
        self.give_director_utc_offset(offset);
        self.publish_utc_offset();
    }

    fn give_director_utc_offset(&mut self, offset: i64) {
        if let Some(d) = self.director.as_mut() {
            let programme = d.programme_mut();
            if programme.utc_offset_minutes != offset {
                tracing::info!(
                    "utc offset is now {offset:+} min (was {:+}); programme slots and seasons follow it",
                    programme.utc_offset_minutes
                );
                programme.utc_offset_minutes = offset;
            }
        }
    }

    /// Start a rebuild when asked, and adopt one that has finished
    /// `[IMPL-SUI-075]`.
    ///
    /// Called before the shortfall check, because a rebuild is exactly what
    /// must **not** happen while the queue is short: the Director is needed to
    /// refill it, and the SD card is needed to decode from it.
    /// Driven through `Playback` rather than `Engine` `[SPEC-BK-020]`: a
    /// rebuild waits on how much is queued, and that is true of any backend.
    fn tend_rebuild(&mut self, engine: &dyn crate::switch::Backend) {
        if let Some(rx) = &self.rebuild {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return, // still building
                Ok(Ok(fresh)) => {
                    self.adopt(*fresh, engine);
                    self.say_reload("rebuilt");
                }
                Ok(Err(e)) => self.say_reload(&format!("rebuild failed: {e}")),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    // The thread died without answering. The old Director is
                    // untouched and still selecting, so this costs nothing but
                    // the attempt -- which is the whole point of building a
                    // replacement rather than dropping the incumbent first.
                    self.say_reload("rebuild thread stopped without answering");
                }
            }
            self.rebuild = None;
            return;
        }

        let asked = match self.controls.lock() {
            Ok(mut c) => {
                // First time through, publish the pool so there is a number to
                // compare a rebuild against.
                if c.pool.is_none() {
                    drop(c);
                    self.publish_pool();
                    match self.controls.lock() {
                        Ok(mut c) => std::mem::take(&mut c.reload_requested),
                        Err(_) => false,
                    }
                } else {
                    std::mem::take(&mut c.reload_requested)
                }
            }
            Err(_) => false,
        };
        if !asked {
            return;
        }
        // Enough audio in hand, or a queue already as full as it will get --
        // waiting past that point would be waiting for something that is not
        // coming.
        let queued_ms: u64 = engine.queued_ms();
        if queued_ms < RELOAD_MIN_QUEUE_MS && engine.shortfall() > 0 {
            self.say_reload(&format!(
                "waiting for {} s of queue before rebuilding ({} s in hand)",
                RELOAD_MIN_QUEUE_MS / 1000,
                queued_ms / 1000
            ));
            // Put the request back: it has not been served, only deferred.
            if let Ok(mut c) = self.controls.lock() {
                c.reload_requested = true;
            }
            return;
        }

        let path = self.db.clone();
        let library = self.library.clone();
        // Taken here, where the rebuild is certain to start: a deferred one
        // above put its request back, and this one stays with it.
        let recompute = self.controls.lock().map(|mut c| std::mem::take(&mut c.similar_recompute_requested)).unwrap_or(false);
        // A player that writes no history writes no similar-song values
        // either: a follower reads the files it is given `[SPEC-SSD-050]`.
        let writes = self.history_written;
        let (tx, rx) = std::sync::mpsc::channel();
        match std::thread::Builder::new()
            .name("director-rebuild".into())
            .spawn(move || {
                step_aside();
                let began = std::time::Instant::now();
                let built = Library::open_split(&path, &library)
                    .and_then(|l| l.director())
                    .map(|mut d| {
                        if writes {
                            crate::similar::after_build(&mut d, &path, &library, recompute);
                        }
                        d
                    })
                    .map(Box::new)
                    .map_err(|e| format!("{e:?}"));
                // Said out loud because it was not: this thread spends about
                // ten seconds of a Pi Zero 2W and left no trace at all, which
                // is why the stutters it caused were attributed to the radio
                // for most of an evening `[PI3-FOUND-220]`.
                tracing::info!("director rebuild finished in {}ms", began.elapsed().as_millis());
                let _ = tx.send(built);
            }) {
            Ok(_) => {
                self.rebuild = Some(rx);
                // Everything heard before now is in the history the build
                // reads; only what is heard from here on needs telling again.
                if self.history_written {
                    self.heard.clear();
                }
                self.say_reload("rebuilding");
                // Said where another process can read it: `mpd_direct`, steering
                // by this listener file, rebuilds its own Director too
                // `[SPEC-DIR-109]`. Not the first build at start: that is this
                // player having none yet, not anything having changed, and
                // `mpd_direct` waits for something that has.
                if let (Some(s), true) = (&self.decisions, self.director.is_some() && self.role == Role::Player) {
                    s.note_director_rebuild();
                }
            }
            Err(e) => self.say_reload(&format!("could not start rebuild: {e}")),
        }
    }

    /// Swap a freshly built Director in, carrying the queue's bookkeeping over.
    ///
    /// The replacement's `last_played` comes from `listener_play_history`,
    /// which does not know about passages that are queued but have not played.
    /// Without re-noting them it would consider their recordings and artists
    /// un-suppressed and could pick a sibling that rotation had ruled out
    /// `[REQ-PD-112]`. The notes are rebuilt rather than moved because each one
    /// holds the *previous* value from the Director that issued it.
    fn adopt(&mut self, fresh: Director, engine: &dyn crate::switch::Backend) {
        self.director = Some(fresh);
        self.notes.clear();
        // The pickers' list is rebuilt from the Director that just landed at
        // the next refill, which may hold slots the last one did not.
        if let Ok(mut c) = self.controls.lock() {
            c.slots.clear();
        }
        // A new Director may have something to choose where the last had not.
        self.fallback_rest = None;
        let now = unix_now();
        // **The sounding passage first, and it is not in `queued_ids`.**
        //
        // A passage leaves the queue the moment it is admitted to the mixer,
        // and `record_play` does not write its history row until it crosses the
        // counted threshold minutes later. Between those two points it is in
        // neither place a fresh Director reads, so it was silently un-noted --
        // and a restart mid-passage left its recording, its work and its artist
        // looking as though they had last played whenever they previously did.
        //
        // Found live on 2026-09-11: `lempi02w` was restarted 3m46s into
        // "Funeral for a Friend / Love Lies Bleeding", and the replacement
        // Director read Elton John's last play as 21 days earlier. Thirteen
        // minutes later it queued another recording of the same song, through
        // an 8-hour artist block that never saw a reason to fire
        // `[GDE-WRK-010]`.
        //
        // Each is marked at the moment it is projected to start, as a pick is
        // marked when chosen `[SPEC-DIR-186]`: the next pick is judged at its
        // own start, and measures each of these from theirs.
        for (id, at) in self.projected_starts(engine, now) {
            self.mark(id, at);
        }
        // **And what was heard while it was built.** The build read the
        // history once, near its start; a play or a skip after that reached
        // only the Director this one replaces. A play is marked and kept, as
        // one that had been queued is; a rejection opens its window.
        self.replay_heard();
        if self.history_written {
            self.heard.clear();
        }
        self.publish_pool();
    }

    /// Tell the running Director again what was heard `[REQ-PD-112]`.
    fn replay_heard(&mut self) {
        let Some(d) = self.director.as_mut() else { return };
        for h in &self.heard {
            match h {
                Heard::Played { passage, at } => {
                    if let Some(note) = d.note_queued(*passage, *at) {
                        d.settle(note);
                    }
                }
                Heard::Rejected { kind, mbid, at } => d.note_rejection(*kind, mbid, *at),
            }
        }
    }

    /// Keep what was heard, while a build is in flight or when nothing heard
    /// is written for one to read.
    fn keep_heard(&mut self, h: Heard) {
        if self.rebuild.is_none() && self.history_written {
            return;
        }
        if self.heard.len() >= HEARD_MAX {
            self.heard.remove(0);
        }
        self.heard.push(h);
    }

    /// When each passage the backend holds is projected to start
    /// `[SPEC-DIR-186]`: the one on air at `now`, and each queued one when what
    /// is ahead of it has played through. Counted back from the end of
    /// everything ahead (`ahead_ms`), each queued passage starting its own
    /// length before the next, so a passage this Director cannot measure
    /// moves only the ones before it.
    fn projected_starts(&self, engine: &dyn crate::switch::Backend, now: i64) -> Vec<(i64, i64)> {
        let length = |id: i64| self.director.as_ref().and_then(|d| d.passage_ms(id)).unwrap_or(0);
        let queued = engine.queued_ids();
        let mut end_ms = engine.ahead_ms();
        let mut starts: Vec<(i64, i64)> = queued
            .iter()
            .rev()
            .map(|&id| {
                end_ms = end_ms.saturating_sub(length(id));
                (id, now + (end_ms / 1000) as i64)
            })
            .collect();
        starts.reverse();
        // The one on air, unless the queue already names it -- MPD's does.
        if let Some(head) = engine.head_position().map(|(id, _)| id) {
            if queued.first() != Some(&head) {
                starts.insert(0, (head, now));
            }
        }
        starts
    }

    /// Mark a passage as coming, in the running Director `[REQ-PD-112]`, as of
    /// `at`: when it is projected to start `[SPEC-DIR-186]`.
    fn mark(&mut self, passage: i64, at: i64) {
        if let Some(note) = self.director.as_mut().and_then(|d| d.note_queued(passage, at)) {
            self.notes.entry(passage).or_default().notes.push_back(note);
        }
    }

    /// Resolve the oldest mark on a passage: kept as a play, or taken back.
    fn resolve_mark(&mut self, passage: i64, played: bool) {
        let Some(marks) = self.notes.get_mut(&passage) else { return };
        let note = marks.notes.pop_front();
        if marks.notes.is_empty() {
            self.notes.remove(&passage);
        }
        if let (Some(note), Some(d)) = (note, self.director.as_mut()) {
            if played {
                d.settle(note);
            } else {
                d.forget_queued(note);
            }
        }
    }

    /// What became of passages since the last pass, as the backend saw it.
    fn hear_outcomes(&mut self, engine: &mut dyn crate::switch::Backend, now: i64) {
        // Never played: it could not be opened, or a person took out their own
        // pick. Either way its mark goes, and nothing else happens.
        for id in engine.take_dropped() {
            self.resolve_mark(id, false);
        }
        for outcome in engine.take_outcomes() {
            match outcome {
                // A person's pick, marked as of where it stands in the queue.
                Outcome::Queued { passage } => {
                    let at = self
                        .projected_starts(&*engine, now)
                        .into_iter()
                        .find(|(id, _)| *id == passage)
                        .map_or(now, |(_, at)| at);
                    self.mark(passage, at);
                }
                Outcome::Played { passage } => {
                    self.resolve_mark(passage, true);
                    self.keep_heard(Heard::Played { passage, at: now });
                }
                // A rejection earns no play, so the mark set when it was queued
                // is taken back, and its window starts now rather than at the
                // next rebuild `[SPEC-PLAY-050]`, `[SPEC-PLAY-055]`.
                Outcome::Rejected { passage, kind, mbid, at } => {
                    self.resolve_mark(passage, false);
                    if let Some(mbid) = mbid {
                        if let Some(d) = self.director.as_mut() {
                            d.note_rejection(kind, &mbid, at);
                        }
                        self.keep_heard(Heard::Rejected { kind, mbid, at });
                    }
                }
                // Counted, for the Rewind pointer to go back to the top by
                // `[SPEC-REW-030]`; nothing here has a use for it.
                Outcome::Departed { .. } => self.departures += 1,
            }
        }
        self.settle_unseen(&*engine);
    }

    /// How many passages have finished or been skipped since this session
    /// began `[SPEC-REW-030]`. A count rather than an event, so a reader that
    /// looks only now and then still sees that one happened.
    pub fn departures(&self) -> u64 {
        self.departures
    }

    /// Settle, as played, the marks of a passage gone from sight for
    /// `NOTE_GRACE` with no word of it. Rotation errs toward what it already
    /// believed was coming, and the map stays bounded.
    fn settle_unseen(&mut self, engine: &dyn crate::switch::Backend) {
        if self.notes.is_empty() {
            return;
        }
        let seen: std::collections::HashSet<i64> = engine
            .queued_ids()
            .into_iter()
            .chain(engine.head_position().map(|(id, _)| id))
            .collect();
        let now = std::time::Instant::now();
        let mut gone = Vec::new();
        for (id, marks) in self.notes.iter_mut() {
            if seen.contains(id) {
                marks.unseen_since = None;
            } else if now.duration_since(*marks.unseen_since.get_or_insert(now)) >= NOTE_GRACE {
                gone.push(*id);
            }
        }
        for id in gone {
            while self.notes.contains_key(&id) {
                self.resolve_mark(id, true);
            }
        }
    }

    /// Put the pool size where the browser can see it.
    fn publish_pool(&self) {
        let Some(c) = self.census() else { return };
        if let Ok(mut ctl) = self.controls.lock() {
            ctl.pool = Some((c.eligible, c.total()));
        }
    }

    fn say_reload(&self, what: &str) {
        if let Ok(mut c) = self.controls.lock() {
            c.reload_status = Some(what.to_string());
        }
    }

    /// Was the player playing when it last saved? `[PI5-PWR-030]`
    ///
    /// A caller decides what to do with that: `lempi` resumes playback, while
    /// `station` starts when told to and has no use for it.
    pub fn resume_playing(&self) -> bool {
        self.resume_playing
    }

    /// Name a passage before it is shown `[REQ-VIS-170]`.
    ///
    /// MusicBrainz first, then the file's own tags for whatever it did not
    /// answer -- which today is every album name, the release tables being
    /// empty until Vipunen fills them. Done once per passage, on the way into the
    /// queue, rather than per render: it touches the disk, and a snapshot goes
    /// out twice a second.
    /// Takes the library rather than `&self` so it can be called while the
    /// Director holds a mutable borrow of its own field -- disjoint fields,
    /// which the compiler will allow only if the borrow is spelled out.
    fn describe(lib: &Library, e: &mut crate::queue::QueueEntry) {
        lib.describe(e);
        if e.naming.mb_title.is_none()
            || e.naming.mb_artist.is_none()
            || e.naming.mb_album.is_none()
        {
            // The scanned copy first: reading tags means probing the file, and
            // this runs on the way into the queue while music is playing
            // `[REQ-VIS-180]`. Falling back to the file keeps an unscanned
            // library working, just more slowly.
            let tags = lib
                .stored_tags(e.passage_id)
                .unwrap_or_else(|| crate::tags::read(&e.path));
            e.naming.apply_tags(tags);
        }
    }

    /// Hand the engine its store, its resume offset, and a full queue.
    pub fn prime(&mut self, engine: &mut Engine) {
        // Before the store is handed over, since it is the thing that holds
        // them: volume and the skip shape as they were last left
        // `[REQ-VIS-155]`. Volume is resolved for the active output
        // `[SPEC-POV-030.4]`.
        if let Some(store) = self.store.as_ref() {
            let active = store.get_active_output();
            if let Some(mut saved) = store.load_settings() {
                let current_db = crate::output::Volume::db_for(saved.volume);
                let resolved_db = store.resolve_output_volume(&active, current_db);
                saved.volume = crate::output::Volume::amplitude_at_db(resolved_db);
                engine.apply_settings(&saved);
            }
        }
        // The queue as it stood, read here because the guard below may need its head.
        let remembered: Vec<i64> =
            self.decisions.as_ref().map(|s| s.load_queue()).unwrap_or_default();
        let mut dropped_on_start = None;
        // `[SPEC-DIR-240]`: a passage the player died on comes straight back
        // with the queue that holds it, where the old random fill broke the loop
        // by accident. The first passage this start will play -- the resume
        // point, or the remembered queue's head when a start died before one was
        // saved -- tried twice, playing, without the player getting past it, is
        // dropped rather than replayed. Once only would drop a song for a crash
        // that had nothing to do with it. Counted before the passage opens, so
        // the start that dies is counted too.
        let first = self.resume_id.map(|id| (id, self.resume_ms)).or(remembered.first().map(|&id| (id, 0)));
        if let (Some((id, at)), true, Some(store)) = (first, self.stopped_playing, self.store.as_ref()) {
            let tries = store.note_resume_attempt(id, at);
            if tries >= 2 {
                tracing::warn!(
                    "passage {id} at {:.1}s: the player has stopped there {tries} times in a row without getting \
                     past it -- dropped rather than replayed [SPEC-DIR-240]",
                    at as f64 / 1000.0
                );
                if self.resume_id == Some(id) {
                    self.resume_id = None;
                    self.resume_ms = 0;
                }
                dropped_on_start = Some(id);
            }
        }
        if let Some(s) = self.store.take() {
            engine.attach_store(s);
        }
        // Read before the `take` below, for the duplicate check after it.
        // A dropped passage is skipped in the remembered queue as well, where it
        // is usually also the head.
        let resumed = self.resume_id.or(dropped_on_start);
        if let Some(id) = self.resume_id.take() {
            match self.lib.passage(id) {
                Ok(mut e) => {
                    Self::describe(&self.lib, &mut e);
                    tracing::info!("resuming passage {id} at {:.1}s", self.resume_ms as f64 / 1000.0);
                    engine.resume_at(self.resume_ms);
                    engine.enqueue(e);
                }
                // The library was rebuilt and the passage renumbered away.
                Err(_) => tracing::warn!("saved passage {id} is no longer in the library"),
            }
        }
        // The queue as it stood `[SPEC-DIR-225]`, and **before** the refill
        // below. The Director is built on its own thread and is not here yet
        // `[IMPL-SUI-075]`, so the only selector this refill would have is the
        // library's fallback, which keeps every rule but rotation and has none
        // of the listener's dials or the programme's character -- harmless
        // for a live rebuild, where the queue is full and it cannot fire, and
        // a poorer start, where the queue is empty and it fills every slot.
        // Restoring first leaves it nothing to fill.
        //
        // Entries arrive with `selected_by` at its `Library::passage` default
        // of `None`, which already means "no selection event to report at all
        // -- a resumed or reconstructed entry". Nothing new to say.
        // `remembered` was read above, for the guard.
        for id in remembered {
            // The head can be named here as well as in `player_state`, if the
            // process stopped between a passage being admitted and the next
            // refill writing the queue without it. Resumed above and queued
            // again here, it would play twice.
            if Some(id) == resumed {
                continue;
            }
            match self.lib.passage(id) {
                Ok(mut e) => {
                    Self::describe(&self.lib, &mut e);
                    engine.enqueue(e);
                }
                // Renumbered away by a rescan `[SPEC-SC-095]`. One passage
                // short is a gap the refill below closes; refusing the rest of
                // the queue over it would not be.
                Err(_) => tracing::warn!("queued passage {id} is no longer in the library"),
            }
        }
        let suppress = engine.snapshot_suppress_h();
        self.refill(engine, suppress);
    }

    /// Top the queue back up to `depth`. Called every tick in a continuous
    /// station; a no-op when the queue is already full, so it is cheap enough
    /// to call unconditionally rather than guessing when it is needed.
    ///
    /// Picks one at a time, telling the Director about each as it goes. Asking
    /// for five at once would weigh all five against the same stale history and
    /// could queue five recordings by one artist `[SPEC-DIR-115]`.
    /// Takes a **backend**, not the engine `[SPEC-BK-020]`. The suppression
    /// windows arrive as an argument because they are the *listener's*
    /// settings, not the backend's: whoever is playing, they are the same.
    pub fn refill(&mut self, engine: &mut dyn crate::switch::Backend, suppress: (u64, u64)) {
        // A follower's windows are the listener's, read from the file.
        self.follow();
        let suppress = self.followed.windows.unwrap_or(suppress);
        // Before anything else, and deliberately before the shortfall check:
        // a rebuild must not start while the queue is short `[IMPL-SUI-075]`.
        self.tend_rebuild(&*engine);
        self.resync_utc_offset();

        // Apply the browser's programme choice before selecting, and report
        // back what is actually in force -- "auto" resolves to a name only the
        // Director can supply.
        let now = unix_now();
        if let (Some(d), Ok(mut c)) = (&mut self.director, self.controls.lock()) {
            // An edited programme, saved from its page `[SPEC-PGM-400]`. Read
            // through the store, which is the connection that wrote it; the
            // picker's list is rebuilt from what the Director now holds.
            if c.programme_changed {
                c.programme_changed = false;
                match self.decisions.as_ref().map(|s| s.load_programme()) {
                    Some(Ok(fresh)) => {
                        d.programme_mut().replace_slots(fresh);
                        c.slots.clear();
                        // The page has already said which slot is held now --
                        // one renewed by new seeds has a new id `[SPEC-PGM-125]`
                        // -- and set below; a hold on a slot that is gone goes.
                        if c.manual_slot.is_some_and(|id| d.programme().slot(id).is_none()) {
                            c.manual_slot = None;
                        }
                        tracing::info!("programme: {} time slot(s) taken from the edit", d.programme().len());
                    }
                    Some(Err(e)) => tracing::error!("programme: the edit could not be read: {e}"),
                    None => tracing::error!("programme: no store to read the edit from"),
                }
            }
            if c.slots.is_empty() {
                c.slots = picker_slots(d.programme());
            }
            if d.programme().manual_slot() != c.manual_slot {
                d.programme_mut().set_manual_slot(c.manual_slot);
            }
            // Compared every pass, so a rebuilt Director, which loads at the
            // default, has it again before it chooses `[SPEC-PTL-010]`.
            if let Some(t) = c.profanity_tolerance {
                if d.profanity_tolerance() != t {
                    d.set_profanity_tolerance(t);
                }
            }
            // The Christmas reserve's switch, by the same rule `[SPEC-XMR-080]`.
            if let Some(on) = c.christmas_reserve {
                if d.christmas_reserve() != on {
                    d.set_christmas_reserve(on);
                }
            }
            // How it measures likeness, and its decay, by the same rule
            // `[SPEC-FDR-012]`, `[SPEC-DIR-208]`.
            if let Some(sim) = c.director_similarity {
                if d.similarity() != sim {
                    d.set_similarity(sim);
                }
            }
            if let Some(decay) = c.rank_decay {
                if d.rank_decay() != decay {
                    d.set_rank_decay(decay);
                }
            }
            c.christmas_ramp = d.christmas_ramp(now);
            c.active_slot = d.programme().active_slot(now).map(|p| p.name.clone());
            // The listener's suppression window lives with the other settings
            // and is persisted by the engine `[REQ-VIS-155]`; the Director is
            // told when it moves `[SPEC-PLAY-050]`.
            if d.suppress_h() != suppress {
                d.set_suppress_h(suppress);
            }
        }

        // What became of each passage the Director marked as coming: a play
        // keeps its mark, anything else gives it back, and a rejection starts
        // its window now `[REQ-PD-112]`, `[SPEC-PLAY-050]`.
        self.hear_outcomes(engine, now);

        let short = engine.shortfall();
        if short == 0 {
            self.remember_queue(&*engine);
            return;
        }
        let mut chosen: Vec<i64> = engine.queued_ids();
        // Kept out of every pick: what is queued, and what has already left
        // the queue for the mixer -- the passage on air and one fading in
        // `[SPEC-DIR-107]`. Rotation holds those out of an ordinary pick, but
        // the relaxed fallback sets rotation aside, and the no-Director
        // fallback never had it; without this either could queue the passage
        // now playing to play again straight after itself.
        let mut skip: Vec<i64> = engine.sounding_ids();
        skip.extend(&chosen);
        // Read once, before the loop: the passage on air does not change while
        // this refill picks, and `engine` is borrowed mutably below.
        let sounding = engine.head_position().map(|(id, _)| id);
        // When the next pick will start, if what is on air and queued plays
        // through without a skip -- the moment whose programme slot it is
        // chosen for `[SPEC-DIR-186]`. Each pick then adds its own length for
        // the one after it.
        let mut ahead_ms = engine.ahead_ms();
        let mut starved = false;
        // A fill that found nothing rests before trying again: the answer is
        // a pass over the whole pool, and refill runs on every tick.
        let resting = self.fallback_rest.is_some_and(|until| std::time::Instant::now() < until);

        if let (Some(d), false) = (&mut self.director, resting) {
            for _ in 0..short {
                // The tail is what this passage will follow, so flow is
                // measured from it [SPEC-DIR-160] -- see `flow_tail`.
                let tail = flow_tail(&chosen, sounding);
                let starts_at = now + (ahead_ms / 1000) as i64;
                // Everything eligible blocked by rotation: a repeat is a better
                // answer than silence [REQ-PD-100], so rotation and recovery
                // are set aside, and nothing else is (`decide_relaxed`).
                let Some(mut decision) = d
                    .decide(starts_at, &mut self.rng, &skip, tail)
                    .or_else(|| d.decide_relaxed(starts_at, &mut self.rng, &skip))
                else {
                    starved = true;
                    break;
                };
                let entry = decision.entry;
                // Marked as of its own start: the pick after it is judged at
                // that pick's start, and measures this one from this one's.
                if let Some(note) = d.note_queued(entry.passage_id, starts_at) {
                    self.notes.entry(entry.passage_id).or_default().notes.push_back(note);
                }
                chosen.push(entry.passage_id);
                skip.push(entry.passage_id);
                ahead_ms += entry.duration_ms();

                // The Director's own bulk pool load never resolves a real
                // artist name for every candidate -- the same reasoning
                // `Library::describe()`'s doc comment gives for not running
                // five correlated subqueries per row, eight thousand times
                // over, to answer a question the selection weighting itself
                // never asks. A runner-up in "It beat" is exactly the
                // handful actually shown on screen once a decision is made
                // `[REQ-VIS-285]`, so it gets the same enrichment a queued
                // entry already does, just for a few rows instead of the
                // whole pool -- before this is recorded or cached, so both
                // sinks carry the same real names the queue would.
                for r in &mut decision.why.runners_up {
                    if let Some(mbid) = &r.mbid {
                        let (title, artist, artist_mbid) = self.lib.recording_names(mbid);
                        if let Some(t) = title {
                            r.title = t;
                        }
                        r.artist = artist;
                        r.artist_mbid = artist_mbid;
                    }
                }

                // Captured before `decision.why` moves into the log below
                // `[REQ-VIS-300]` -- the same field the runner-up
                // enrichment above already reads. `"auto"` marks a genuine
                // Director pick with no programme slot in force, distinct from
                // `None` on the entry itself, which means "no selection
                // event to report at all" (a resumed or reconstructed
                // entry, never this one).
                let picked_by = decision.why.slot.clone().unwrap_or_else(|| "auto".into());

                // Recording the reasoning must never be able to stop the
                // music, so both sinks are best-effort [SPEC-DIR-190].
                if let (Some(store), true) = (&self.decisions, self.role.writes()) {
                    match serde_json::to_string(&decision.why) {
                        Ok(json) => {
                            if let Err(e) =
                                store.record_decision(now, entry.passage_id, decision.why.slot_id, &json)
                            {
                                tracing::error!("record decision: {e}");
                            }
                        }
                        Err(e) => tracing::error!("encode decision: {e}"),
                    }
                }
                // The reasoning, encoded before the log consumes it.
                let why_json = serde_json::to_string(&decision.why).ok();
                if let Ok(mut log) = self.explanations.lock() {
                    log.insert(decision.why);
                }
                let mut entry = entry;
                entry.selected_by = Some(picked_by);
                Self::describe(&self.lib, &mut entry);
                // A short human reading of the flavor, for clients that can
                // show a string and nothing else `[SPEC-MPD-050]`.
                // `d` is the director already borrowed for this pass; asking
                // self.director again here would borrow it twice.
                let flavor = entry
                    .mbid
                    .as_deref()
                    .and_then(|m| d.flavor_summary(m, 3))
                    .unwrap_or_default();
                let passage_id = entry.passage_id;
                // What a guest cannot say for itself `[SPEC-MPD-052]`: the
                // title comes from MusicBrainz and a capture's file tags have
                // none, so a third of the library would arrive unnamed.
                let title = entry.title();
                let artist = entry.artist().unwrap_or_default();
                engine.enqueue(entry);
                // **After** the enqueue: a sticker is addressed by the URI the
                // backend has only just chosen for this passage.
                if let Some(json) = why_json {
                    engine.publish(&crate::switch::Published {
                        passage_id,
                        why: &json,
                        flavor: &flavor,
                        title: &title,
                        artist: &artist,
                        chosen_at: now,
                    });
                }
            }
        }

        if starved {
            // Nothing may be played, even with rotation set aside: every radio
            // passage is held, declined, out of its season, or turned down.
            // Silence is then the honest answer, and the pool on the page
            // reads zero `[REQ-PD-100]`.
            self.fallback_rest = Some(std::time::Instant::now() + FALLBACK_REST);
            self.refill_failed(
                "nothing may be chosen: every radio passage is held, declined, out of its \
                 season or turned down"
                    .into(),
            );
        }

        // No Director yet: the library's own fallback, with every rule but
        // rotation `[SPEC-DIR-230]`. Rested after a fill that found nothing,
        // so an empty answer is not recomputed on every tick.
        let still_short = engine.shortfall();
        if still_short > 0 && self.director.is_none() && !resting {
            let mut queued = engine.sounding_ids();
            queued.extend(engine.queued_ids());
            // Judged as of when the first of the batch will start
            // `[SPEC-DIR-186]`; the batch is one draw, so one time for it.
            let first_start = now + (engine.ahead_ms() / 1000) as i64;
            match self.lib.fallback_radio(still_short, first_start, suppress, &queued, &mut self.rng) {
                Ok(entries) if entries.is_empty() => {
                    self.fallback_rest = Some(std::time::Instant::now() + FALLBACK_REST);
                    self.refill_failed(
                        "no radio passage may be played until the Director is built: every \
                         one is held, declined or out of its season"
                            .into(),
                    );
                }
                Ok(entries) => {
                    self.fallback_rest = None;
                    self.refill_recovered();
                    entries.into_iter().for_each(|mut e| {
                        // Also an auto-selection, with no programme slot steering it
                        // `[REQ-VIS-300]` `[SPEC-FREQ-035]` -- the same "auto" the main loop
                        // above uses when no slot is in force.
                        e.selected_by = Some("auto".into());
                        Self::describe(&self.lib, &mut e);
                        engine.enqueue(e);
                    })
                }
                Err(e) => {
                    self.fallback_rest = Some(std::time::Instant::now() + FALLBACK_REST);
                    self.refill_failed(e.to_string());
                }
            }
        } else if !starved && still_short == 0 {
            self.refill_recovered();
        }
        self.remember_queue(&*engine);
    }

    /// Say why the queue could not be filled -- once, and again only if the
    /// reason changes; repeats are counted.
    fn refill_failed(&mut self, msg: String) {
        match &mut self.refill_failing {
            Some((last, n)) if *last == msg => *n += 1,
            _ => {
                tracing::error!("refill: {msg} (repeats are counted, not logged, until it clears)");
                self.refill_failing = Some((msg, 1));
            }
        }
    }

    fn refill_recovered(&mut self) {
        if let Some((_, n)) = self.refill_failing.take() {
            tracing::info!("refill: recovered after {n} failed attempt(s)");
        }
    }

    /// Write the queue down when it has changed `[SPEC-DIR-225]`.
    ///
    /// Called from **both** of `refill`'s exits, not only the one that queued
    /// something: a passage the listener added or removed by hand changes the
    /// queue with no shortfall to notice it, and a queue remembered only when
    /// the Director touches it would forget exactly the entries chosen by a
    /// person.
    ///
    /// Gated on the ids actually differing, the way `Engine::persist` gates
    /// the resume point: `refill` runs every tick, and a write per tick would
    /// dominate a loop that is otherwise sub-millisecond.
    ///
    /// Best-effort. Failing to remember the queue costs a restart its place;
    /// interrupting the music over it would cost more.
    fn remember_queue(&mut self, engine: &dyn Playback) {
        let ids: Vec<i64> = engine
            .queued_ids()
            .into_iter()
            .filter(|&id| id > 0)
            .collect();
        if ids == self.saved_queue {
            return;
        }
        // The player's queue only: a follower's is MPD's, and writing it here
        // would overwrite the player's remembered queue with another's.
        let (Some(store), Role::Player) = (&self.decisions, self.role) else { return };
        if let Err(e) = store.save_queue(&ids) {
            tracing::error!("save queue: {e}");
            return;
        }
        self.saved_queue = ids;
    }

    /// Hand over **without restarting the passage that is playing**
    /// `[SPEC-BK-065]`.
    ///
    /// The session is the only thing here holding a library, which is why the
    /// transfer lives on it: `[SPEC-BK-030]` carries **passage ids**, and only
    /// the library can turn one back into something playable. Spans are read
    /// again on arrival rather than carried, because a span belongs to the
    /// passage and not to whichever backend last played it. What did not make
    /// it comes back in `carried.lost` -- see `switch::carry_queue`.
    ///
    /// **The only handoff there is.** There was a queue-only one beside it until
    /// this shipped, and it was the wrong answer kept alive: a queue is what is
    /// *waiting*, while the passage actually sounding lives elsewhere and never
    /// crossed at all, so a switch mid-song lost the song. This carries it, at
    /// the position it had reached, and orders the two sides so there is no
    /// silence between them:
    ///
    /// 1. read the outgoing side's head **and** its queue;
    /// 2. build them into the incoming side while the outgoing one still sounds;
    /// 3. tell the incoming side where to start;
    /// 4. wait until it is actually sounding — measured at 14–27 ms for MPD;
    /// 5. only then fade the outgoing side out.
    ///
    /// **Step 4 is why this blocks.** The alternative is to spread the stages
    /// over several passes of the caller's loop, which buys nothing: the ring
    /// holds about 14 seconds and the wait is capped two orders of magnitude
    /// inside that. A handoff that returns before the other side is audible
    /// would be reporting something that has not happened `[PI3-API-030]`.
    ///
    /// **`lead_ms` is added to the position**, because the incoming side starts
    /// in a moment rather than now. Two independent players are not sample
    /// aligned and this does not pretend to be — the promise is that no music is
    /// repeated and none is skipped, not that the seam is inaudible.
    pub fn hand_over_seamless(
        &mut self,
        sw: &mut crate::switch::Switching,
        target: crate::switch::Side,
        fade_ms: u64,
        lead_ms: u64,
    ) -> Result<Handoff, String> {
        use crate::switch::Side;
        if target == sw.active() {
            return Ok(Handoff::default());
        }
        if target == Side::Guest && !sw.has_guest() {
            return Err("no guest backend is attached".into());
        }

        sw.refresh();
        let head = sw.head_position();
        // Whether the outgoing side has already written this passage's play,
        // so the incoming one does not write a second `[SPEC-BK-065]`.
        let counted = sw.head_counted();
        // The sounding passage goes first, then what was waiting behind it.
        let sounding = head.map(|(id, _)| id);
        let mut ids: Vec<i64> = sounding.into_iter().collect();
        ids.extend(sw.queued_ids().into_iter().filter(|id| Some(*id) != sounding));

        let lib = &self.lib;
        let build = |id: i64| {
            lib.passage(id)
                .map(|mut e| {
                    lib.describe(&mut e);
                    e
                })
                .ok()
        };
        // A passage with almost nothing left is not worth carrying: it would
        // arrive already over, and MPD ends a song seeked past its span
        // `[SPEC-BK-055]`. Dropping it starts the handoff at the next one.
        let resume = match head {
            Some((id, pos)) => build(id).and_then(|e| {
                let span = e.end_ms.saturating_sub(e.start_ms);
                let at = pos + lead_ms;
                (at + TAIL_NOT_WORTH_CARRYING_MS < span).then_some((id, at))
            }),
            None => None,
        };
        if head.is_some() && resume.is_none() {
            ids.remove(0);
        }

        let Some(into) = sw.side_mut(target) else {
            return Err("no guest backend is attached".into());
        };
        let mut carried = crate::switch::carry_queue(&ids, into, build);
        carried.moved.dedup();
        if let Some((id, at)) = resume {
            into.resume_at(at);
            if counted {
                into.adopt_counted(id);
            }
        }

        // Wait for the incoming side to be audible, then stop the outgoing one.
        let began = std::time::Instant::now();
        let mut took_ms = None;
        while began.elapsed() < std::time::Duration::from_millis(SOUNDING_WAIT_MS) {
            into.tick();
            into.refresh();
            if into.head_position().is_some() {
                took_ms = Some(began.elapsed().as_millis() as u64);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let stopped = sw.stop_and_flip(target, fade_ms)?;

        // Both what did not make it across and what the incoming side had
        // dropped before it -- the same un-counting the loop gives a drop
        // `[REQ-PD-112]`.
        for id in carried.lost.iter().chain(&carried.earlier) {
            self.resolve_mark(*id, false);
        }
        Ok(Handoff { carried, stopped: Some(stopped), resumed: resume, took_ms })
    }

    /// How the pool looks right now — for the panel, and for diagnosing a
    /// station that has gone quiet `[SPEC-DIR-190]`.
    pub fn census(&self) -> Option<crate::director::library::Census> {
        self.director.as_ref().map(|d| d.census(unix_now()))
    }

    /// Share the reasoning with a UI. Cloning the handle, not the data.
    pub fn explanations(&self) -> Explanations {
        Arc::clone(&self.explanations)
    }

    /// Share programme control with a UI.
    pub fn controls(&self) -> SharedControls {
        Arc::clone(&self.controls)
    }

    /// The Pause slot in force now, a hold included `[SPEC-PAU-020]`:
    /// `Some(None)` while a music slot is, and `None` before there is a
    /// Director to ask -- which is not the same as music, and the host acts
    /// on neither.
    pub fn pause_slot_now(&self) -> Option<Option<i64>> {
        let d = self.director.as_ref()?;
        Some(d.programme().pause_slot_at(unix_now()).map(|p| p.id))
    }

    /// A slot's name, for a line in the log.
    pub fn slot_name(&self, id: i64) -> Option<String> {
        self.director.as_ref()?.programme().slot(id).map(|p| p.name.clone())
    }

    /// What a Pause slot will put back, as the store kept it `[SPEC-PAU-080]`.
    pub fn load_pause_held(&self) -> Option<crate::pause_slots::Held> {
        self.decisions.as_ref()?.load_pause_held().and_then(|v| crate::pause_slots::Held::from_setting(&v))
    }

    /// Keep it, or clear it. A write that fails costs only a restart in the
    /// middle of a Pause slot starting it again; said in the log.
    pub fn keep_pause_held(&self, held: Option<crate::pause_slots::Held>) {
        let Some(s) = self.decisions.as_ref() else { return };
        if let Err(e) = s.save_pause_held(held.map(|h| h.to_setting()).as_deref()) {
            tracing::error!("pause slots: could not keep what to put back: {e}");
        }
    }

    /// The programme slot in force `[SPEC-DIR-180]`.
    pub fn slot(&self) -> Option<String> {
        let d = self.director.as_ref()?;
        d.programme().active_slot(unix_now()).map(|p| p.name.clone())
    }

    pub fn depth(&self) -> usize {
        self.depth
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::path::PathHandle;

    /// A library with enough radio passages that a uniform draw reproducing a
    /// given order is not something a test could mistake for a restore: six
    /// passages give 120 possible orderings of any three.
    fn library_on_disk(name: &str) -> std::path::PathBuf {
        let tmp = std::env::temp_dir()
            .join(format!("lempi-sess-{name}-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&tmp);
        let c = rusqlite::Connection::open(&tmp).unwrap();
        c.execute_batch(
            "CREATE TABLE files (file_id INTEGER PRIMARY KEY, audio_md5 TEXT, path TEXT NOT NULL,
                 size_bytes INTEGER, mtime REAL, format TEXT, duration_ms INTEGER,
                 first_seen TEXT, last_seen TEXT);
             CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, file_id INTEGER NOT NULL,
                 kind TEXT NOT NULL, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL,
                 lead_in_ms INTEGER, lead_out_ms INTEGER, gain_db REAL, boundary_src TEXT,
                 fade_in_ms INTEGER NOT NULL DEFAULT 20, fade_out_ms INTEGER NOT NULL DEFAULT 20,
                 fade_in_curve TEXT NOT NULL DEFAULT 'exponential',
                 fade_out_curve TEXT NOT NULL DEFAULT 'exponential');
             CREATE TABLE passage_recordings (passage_id INTEGER, mbid TEXT,
                 weight REAL DEFAULT 1.0, source TEXT);",
        )
        .unwrap();
        for id in 1..=6i64 {
            c.execute(
                "INSERT INTO files VALUES (?1,'md5',?2,1,1.0,'mp3',300000,'t','t')",
                rusqlite::params![id, format!("/m/{id}.mp3")],
            )
            .unwrap();
            c.execute(
                "INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src)
                 VALUES (?1, ?1, 'radio', 0, 300000, 'src')",
                [id],
            )
            .unwrap();
        }
        crate::test_catalogue::give_uids(&c);
        drop(c);
        // Opened once so the listener-side tables exist, exactly as they do on
        // a real installation before a session is ever started.
        drop(PlayerStore::open(&tmp).unwrap());
        tmp
    }

    /// **The startup bypass, in a test** `[SPEC-DIR-225]`.
    ///
    /// The Director is built on its own thread and is not there yet when
    /// `prime` runs `[IMPL-SUI-075]`, so without a remembered queue the only
    /// selector available is the library's fallback. When it was uniform
    /// random, that is how 149 children's passages, excluded from every
    /// weighted selection, reached the appliance's speakers anyway; it keeps
    /// the occasion floor now, but a remembered queue is still the better
    /// start.
    #[test]
    fn a_remembered_queue_is_restored_rather_than_drawn_at_random() {
        let tmp = library_on_disk("restore");
        PlayerStore::open(&tmp).unwrap().save_queue(&[5, 2, 6]).unwrap();

        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let (mut engine, _h) = Engine::new(PathHandle::silent(), 5);
        session.prime(&mut engine);

        let queued: Vec<i64> = engine.queued().map(|e| e.passage_id).collect();
        assert_eq!(
            &queued[..3],
            &[5, 2, 6],
            "the remembered queue comes back in play order, ahead of any refill"
        );
        let _ = std::fs::remove_file(&tmp);
    }

    /// `[SPEC-DIR-240]` A passage the player died on twice, playing, at the same
    /// point, is dropped rather than replayed -- from the resume point and from
    /// the remembered queue, where it is the head. Once only is replayed: one
    /// crash may have had nothing to do with it. Progress, or a pause, never
    /// counts against it.
    #[test]
    fn a_passage_the_player_died_on_twice_is_not_replayed() {
        let tmp = library_on_disk("crashloop");
        let store = PlayerStore::open(&tmp).unwrap();
        store.save(Some(5), 1234, true).unwrap();
        store.save_queue(&[5, 2, 6]).unwrap();
        drop(store);
        // A start the player does not survive: the engine is never dropped, so
        // nothing saves on the way out, as after a crash.
        let start = || -> Vec<i64> {
            let mut session = Session::open(&tmp, &tmp, 5).unwrap();
            let (mut engine, _h) = Engine::new(PathHandle::silent(), 5);
            session.prime(&mut engine);
            let ids = engine.queued().map(|e| e.passage_id).collect();
            std::mem::forget(engine);
            ids
        };
        assert_eq!(start()[0], 5, "the first start after a stop replays it");
        let second = start();
        // Dropped from the resume point and the remembered queue; the refill may
        // still draw it later, as any eligible passage -- "no other effect".
        assert_eq!(&second[..2], &[2, 6], "the second start at the same point drops it: {second:?}");

        // Progress moves the resume point past the margin: counted from one again.
        PlayerStore::open(&tmp).unwrap().save(Some(5), 1234 + 60_000, true).unwrap();
        assert_eq!(start()[0], 5, "a point well past the last is a new count");
        // A few seconds further on is the same place, as a mid-passage crash saves it.
        PlayerStore::open(&tmp).unwrap().save(Some(5), 1234 + 64_000, true).unwrap();
        assert_ne!(start()[0], 5, "a few seconds on is no progress: dropped");

        // Paused, it was not playing when it stopped: never counted.
        PlayerStore::open(&tmp).unwrap().save(Some(5), 9000, false).unwrap();
        assert_eq!((start()[0], start()[0], start()[0]), (5, 5, 5), "a paused resume point is never dropped");

        // A start that died before saving any passage: the queue's head is what
        // it was opening, and is what is counted.
        let store = PlayerStore::open(&tmp).unwrap();
        store.save(None, 0, true).unwrap();
        store.save_queue(&[2, 6, 5]).unwrap();
        drop(store);
        assert_eq!(start()[0], 2, "the head is played the first time");
        let again = start();
        assert_eq!(&again[..2], &[6, 5], "and dropped the second: {again:?}");
        let _ = std::fs::remove_file(&tmp);
    }

    /// A file-backed library with the tables `Director::load` needs.
    ///
    /// Separate from `library_on_disk`, deliberately: adding these to the
    /// shared fixture would give every other session test a real Director
    /// where it currently exercises the no-Director fallback, which is a
    /// different thing from what those tests are about.
    fn director_library_on_disk(name: &str) -> std::path::PathBuf {
        let tmp = std::env::temp_dir()
            .join(format!("lempi-dir-{name}-{}.db", std::process::id()));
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
             CREATE TABLE listener_preferences (subject_kind TEXT, subject_id TEXT,
                 rotation REAL, recovery REAL, restraint REAL);
             CREATE TABLE listener_play_history (play_id INTEGER PRIMARY KEY,
                 played_at INTEGER, passage_uid TEXT, mbid TEXT);
             CREATE TABLE listener_settings (id INTEGER PRIMARY KEY,
                 artist_time_scale REAL, recording_time_scale REAL, updated_at TEXT);
             CREATE TABLE listener_occasions (characteristic TEXT, class TEXT, interp TEXT);
             CREATE TABLE listener_occasion_points (characteristic TEXT, class TEXT,
                 month INTEGER, day INTEGER, multiplier REAL);
             CREATE TABLE flavor (subject_kind TEXT, subject_id TEXT, characteristic TEXT,
                 class TEXT, value REAL, source TEXT, accuracy REAL);
             INSERT INTO files (file_id, path, duration_ms) VALUES (1, '/m/a.mp3', 600000);
             -- three 180 s radio passages, one album passage that must never appear
             INSERT INTO passages VALUES (1,1,'radio',0,180000,0,0,0.0);
             INSERT INTO passages VALUES (2,1,'radio',0,180000,0,0,0.0);
             INSERT INTO passages VALUES (3,1,'radio',0,180000,0,0,0.0);
             INSERT INTO passages VALUES (4,1,'album',0,180000,0,0,0.0);
             INSERT INTO passage_recordings VALUES (1,'rec-a',1.0),(2,'rec-b',1.0),(3,'rec-c',1.0);
             INSERT INTO recording_artists VALUES ('rec-a','art-1'),('rec-b','art-2'),
                                                  ('rec-c','art-3');
             -- Added after the fact, exactly like the real migration
             -- (`tools/add_fade_columns.py`) adds them to a live database
             -- `[SPEC-SUI-226]` -- so every existing bare `INSERT INTO
             -- passages VALUES (...)` above keeps working unmodified,
             -- backfilled with the same default a real ALTER TABLE gives
             -- every existing row.
             ALTER TABLE passages ADD COLUMN fade_in_ms INTEGER NOT NULL DEFAULT 20;
             ALTER TABLE passages ADD COLUMN fade_out_ms INTEGER NOT NULL DEFAULT 20;
             ALTER TABLE passages ADD COLUMN fade_in_curve TEXT NOT NULL DEFAULT 'exponential';
             ALTER TABLE passages ADD COLUMN fade_out_curve TEXT NOT NULL DEFAULT 'exponential';",
        )
        .unwrap();
        crate::test_catalogue::give_uids(&c);
        drop(c);
        tmp
    }

    /// A backend that is **sounding but has an empty queue** -- the shape a
    /// restart leaves behind, and the one `queued_ids` alone cannot describe.
    struct Sounding(i64);

    impl Playback for Sounding {
        fn capabilities(&self) -> crate::playback::Capabilities {
            crate::playback::Capabilities::FULL
        }
        fn enqueue(&mut self, _e: crate::queue::QueueEntry) {}
        fn queued_ids(&self) -> Vec<i64> {
            Vec::new() // admitted to the mixer, so no longer queued
        }
        fn queued_ms(&self) -> u64 {
            0
        }
        fn shortfall(&self) -> usize {
            0
        }
        fn take_dropped(&mut self) -> Vec<i64> {
            Vec::new()
        }
        fn resume_at(&mut self, _position_ms: u64) {}
        fn tick(&mut self) -> usize {
            0
        }
        fn is_shutdown(&self) -> bool {
            false
        }
    }
    impl crate::switch::FadeOut for Sounding {
        fn fade_out(&mut self, _ms: u64) -> crate::switch::Stopped {
            crate::switch::Stopped::Cut
        }
    }
    impl crate::switch::Publish for Sounding {
        fn publish(&mut self, _p: &crate::switch::Published<'_>) {}
    }
    impl crate::switch::Progress for Sounding {
        fn head_position(&self) -> Option<(i64, u64)> {
            Some((self.0, 1_000))
        }
    }

    /// One passage on air, nothing queued, room for one more: the refill's
    /// view when everything else is held by rotation.
    struct OnAir {
        on_air: i64,
        got: Vec<i64>,
    }

    impl Playback for OnAir {
        fn capabilities(&self) -> crate::playback::Capabilities {
            crate::playback::Capabilities::FULL
        }
        fn enqueue(&mut self, e: crate::queue::QueueEntry) {
            self.got.push(e.passage_id);
        }
        fn queued_ids(&self) -> Vec<i64> {
            self.got.clone()
        }
        fn queued_ms(&self) -> u64 {
            0
        }
        fn shortfall(&self) -> usize {
            usize::from(self.got.is_empty())
        }
        fn take_dropped(&mut self) -> Vec<i64> {
            Vec::new()
        }
        fn resume_at(&mut self, _position_ms: u64) {}
        fn tick(&mut self) -> usize {
            0
        }
        fn is_shutdown(&self) -> bool {
            false
        }
    }
    impl crate::switch::FadeOut for OnAir {
        fn fade_out(&mut self, _ms: u64) -> crate::switch::Stopped {
            crate::switch::Stopped::Cut
        }
    }
    impl crate::switch::Publish for OnAir {
        fn publish(&mut self, _p: &crate::switch::Published<'_>) {}
    }
    impl crate::switch::Progress for OnAir {
        fn head_position(&self) -> Option<(i64, u64)> {
            Some((self.on_air, 1_000))
        }
    }

    /// An hour of music already ahead, an empty queue, room for two.
    struct Behind {
        ahead_ms: u64,
        got: Vec<crate::queue::QueueEntry>,
    }

    impl Playback for Behind {
        fn capabilities(&self) -> crate::playback::Capabilities {
            crate::playback::Capabilities::FULL
        }
        fn enqueue(&mut self, e: crate::queue::QueueEntry) {
            self.got.push(e);
        }
        fn queued_ids(&self) -> Vec<i64> {
            self.got.iter().map(|e| e.passage_id).collect()
        }
        fn queued_ms(&self) -> u64 {
            0
        }
        fn ahead_ms(&self) -> u64 {
            self.ahead_ms
        }
        fn shortfall(&self) -> usize {
            2usize.saturating_sub(self.got.len())
        }
        fn take_dropped(&mut self) -> Vec<i64> {
            Vec::new()
        }
        fn resume_at(&mut self, _position_ms: u64) {}
        fn tick(&mut self) -> usize {
            0
        }
        fn is_shutdown(&self) -> bool {
            false
        }
    }
    impl crate::switch::FadeOut for Behind {
        fn fade_out(&mut self, _ms: u64) -> crate::switch::Stopped {
            crate::switch::Stopped::Cut
        }
    }
    impl crate::switch::Publish for Behind {
        fn publish(&mut self, _p: &crate::switch::Published<'_>) {}
    }
    impl crate::switch::Progress for Behind {
        fn head_position(&self) -> Option<(i64, u64)> {
            None
        }
    }

    /// Each pick is chosen for the slot in force when it will start
    /// `[SPEC-DIR-186]`: behind what the backend already holds, and behind
    /// every pick made before it in the same refill.
    #[test]
    fn each_pick_starts_behind_what_is_ahead_of_it() {
        let tmp = director_library_on_disk("ahead");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        let mut b = Behind { ahead_ms: 3_600_000, got: Vec::new() };
        let before = unix_now();
        session.refill(&mut b, (0, 0));
        assert_eq!(b.got.len(), 2, "both wanted were filled");
        let log = session.explanations();
        let log = log.lock().unwrap();
        let first = log.get(b.got[0].passage_id).expect("the first pick's record").starts_at;
        let second = log.get(b.got[1].passage_id).expect("the second pick's record").starts_at;
        assert!((before + 3600..=unix_now() + 3600).contains(&first), "an hour ahead: {first} from {before}");
        assert_eq!(second, first + (b.got[0].duration_ms() / 1000) as i64, "and the second behind the first");
        drop(log);
        let _ = std::fs::remove_file(&tmp);
    }

    /// A pick is marked as of when it will start, not when it was chosen
    /// `[SPEC-DIR-186]`: picks are judged at their own starts, so the next
    /// measures this one from this one's. An hour ahead, the recording's 4.2
    /// days of rotation run from an hour from now -- half an hour short of
    /// them it is still held out, where a mark made now would have freed it.
    #[test]
    fn a_pick_is_marked_as_of_when_it_will_start() {
        let tmp = director_library_on_disk("marked-at-start");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        session.build_director_now().unwrap();
        let mut b = Behind { ahead_ms: 3_600_000, got: Vec::new() };
        session.refill(&mut b, (0, 0));
        let pick = b.got[0].passage_id;
        let starts = session.explanations().lock().unwrap().get(pick).unwrap().starts_at;
        let rotation = crate::director::frequency::seconds(crate::director::frequency::DEF_ROTATION_REC) as i64;
        let held = |at: i64| {
            session.director.as_ref().unwrap().weigh_all(at).iter()
                .any(|(e, w)| e.passage_id == pick && !w.is_eligible())
        };
        assert!(held(starts + rotation - 1800), "held out until its rotation has run from its own start");
        // A day past it, well clear of the weight floor its ramp starts under.
        assert!(!held(starts + rotation + 86_400), "and free after");
        let _ = std::fs::remove_file(&tmp);
    }

    /// The passage on air is out of the queue but must not be picked again
    /// `[SPEC-DIR-107]`. With every passage held by rotation the relaxed
    /// fallback sets rotation aside, and before this it would draw the one
    /// playing as readily as any other -- to play straight after itself.
    #[test]
    fn the_passage_on_air_is_never_picked_to_follow_itself() {
        let tmp = director_library_on_disk("onair");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        let now = unix_now();
        for id in [1, 2, 3] {
            session.mark(id, now); // all three held by rotation
        }
        for seed in 0..40 {
            session.rng = Rng::seeded(seed);
            session.fallback_rest = None;
            let mut b = OnAir { on_air: 3, got: Vec::new() };
            session.refill(&mut b, (0, 0));
            assert_eq!(b.got.len(), 1, "seed {seed}: the relaxed fallback still fills the slot");
            assert_ne!(b.got[0], 3, "seed {seed}: the passage on air was queued to follow itself");
            session.notes.clear();
        }
        let _ = std::fs::remove_file(&tmp);
    }

    /// A follower beside the player `[SPEC-DIR-109]`: without `write` it
    /// records nothing it chooses, never the remembered queue, never the
    /// rebuild stamp; and it follows what the player changes in the file.
    #[test]
    fn a_follower_writes_nothing_of_the_players_and_follows_its_changes() {
        let tmp = director_library_on_disk("follower");
        // The player has a queue remembered, and has rebuilt once.
        let player = PlayerStore::open(&tmp).unwrap();
        // Two of its own passages: a queue holds only passages its catalogue has.
        player.save_queue(&[3, 1]).unwrap();
        player.note_director_rebuild();
        let mut session = Session::open_follower(&tmp, &tmp, 5, false).unwrap();
        session.build_director_now().unwrap();
        let mut b = Behind { ahead_ms: 0, got: Vec::new() };
        session.refill(&mut b, (0, 0));
        assert_eq!(b.got.len(), 2, "it chose");
        let decisions: i64 = rusqlite::Connection::open(&tmp)
            .unwrap()
            .query_row("SELECT COUNT(*) FROM selection_decisions", [], |r| r.get(0))
            .unwrap_or(0);
        assert_eq!(decisions, 0, "and recorded none of it, without write");
        assert_eq!(player.load_queue(), vec![3, 1], "the player's remembered queue is the player's");

        // Its own rebuild leaves the stamp alone; the player's starts one here.
        let stamp = player.director_rebuilt_at();
        session.controls().lock().unwrap().reload_requested = true;
        session.followed.at = None;
        let mut full = Behind { ahead_ms: 0, got: b.got.clone() };
        session.refill(&mut full, (0, 0));
        assert!(session.rebuild.is_some(), "a rebuild asked for started");
        assert_eq!(player.director_rebuilt_at(), stamp, "and wrote no stamp of its own");
        session.rebuild = None;

        player.note_director_rebuild();
        rusqlite::Connection::open(&tmp)
            .unwrap()
            .execute_batch(
                "INSERT INTO listener_programs (program_id, name, start_time) VALUES (31, 'Late', '23:00');
                 INSERT INTO player_settings (key, value, updated_at) VALUES ('manual_program', '31', 'now');",
            )
            .unwrap();
        session.followed.at = None;
        session.refill(&mut full, (0, 0));
        assert!(session.rebuild.is_some(), "the player's rebuild is followed");
        let d = session.director.as_ref().unwrap();
        assert!(d.programme().slot(31).is_some(), "and its programme edit");
        assert_eq!(d.programme().manual_slot(), Some(31), "and the slot it holds");

        // And the player's profanity tolerance `[SPEC-PTL-030]`.
        let held = d.profanity_tolerance();
        assert_eq!(held.get(), 1.0, "none set, none considered");
        player
            .save_profanity_tolerance(crate::director::frequency::ProfanityTolerance::new(0.4))
            .unwrap();
        session.followed.at = None;
        session.refill(&mut full, (0, 0));
        let d = session.director.as_ref().unwrap();
        assert_eq!(d.profanity_tolerance().get(), 0.4, "the player's, followed");
        let _ = std::fs::remove_file(&tmp);
    }

    /// The tolerance is read at open and reaches a Director built later, as
    /// the held slot does `[SPEC-PTL-010]`; a change from the page reaches it
    /// on the next refill.
    #[test]
    fn the_profanity_tolerance_reaches_the_director() {
        use crate::director::frequency::ProfanityTolerance;
        let tmp = director_library_on_disk("profanity-tolerance");
        PlayerStore::open(&tmp).unwrap().save_profanity_tolerance(ProfanityTolerance::new(0.3)).unwrap();
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        assert_eq!(
            session.controls().lock().unwrap().profanity_tolerance,
            Some(ProfanityTolerance::new(0.3)),
            "read at open, before any Director"
        );
        session.build_director_now().unwrap();
        let mut b = Behind { ahead_ms: 0, got: Vec::new() };
        session.refill(&mut b, (0, 0));
        assert_eq!(session.director.as_ref().unwrap().profanity_tolerance().get(), 0.3);

        session.controls().lock().unwrap().profanity_tolerance = Some(ProfanityTolerance::new(0.0));
        session.refill(&mut b, (0, 0));
        assert_eq!(session.director.as_ref().unwrap().profanity_tolerance().get(), 0.0, "live");
        let _ = std::fs::remove_file(&tmp);
    }

    /// The Christmas reserve switch is read at open, reaches a Director built
    /// later, and follows the page `[SPEC-XMR-080]`.
    #[test]
    fn the_christmas_reserve_switch_reaches_the_director() {
        let tmp = director_library_on_disk("christmas-reserve");
        assert!(PlayerStore::open(&tmp).unwrap().load_christmas_reserve(), "on when never set");
        PlayerStore::open(&tmp).unwrap().save_christmas_reserve(false).unwrap();
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        assert_eq!(session.controls().lock().unwrap().christmas_reserve, Some(false), "read at open");
        session.build_director_now().unwrap();
        let mut b = Behind { ahead_ms: 0, got: Vec::new() };
        session.refill(&mut b, (0, 0));
        assert!(!session.director.as_ref().unwrap().christmas_reserve());

        session.controls().lock().unwrap().christmas_reserve = Some(true);
        session.refill(&mut b, (0, 0));
        assert!(session.director.as_ref().unwrap().christmas_reserve(), "live");
        PlayerStore::open(&tmp).unwrap().save_christmas_reserve(true).unwrap();
        assert!(PlayerStore::open(&tmp).unwrap().load_christmas_reserve(), "and kept");
        let _ = std::fs::remove_file(&tmp);
    }

    /// A Pause slot held by hand is the Pause slot in force, named for the
    /// log, and what it will put back is kept over a restart
    /// `[SPEC-PAU-020]`, `[SPEC-PAU-080]`. Before a Director there is no answer.
    #[test]
    fn the_pause_slot_in_force_is_read_and_what_it_puts_back_is_kept() {
        use crate::pause_slots::Held;
        let tmp = director_library_on_disk("pause-slot");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        assert_eq!(session.pause_slot_now(), None, "no Director yet: unknown, not music");
        rusqlite::Connection::open(&tmp)
            .unwrap()
            .execute_batch(
                "INSERT INTO listener_programs (program_id, name, start_time, pause) VALUES (41, 'Nap', '03:00', 1);
                 INSERT INTO player_settings (key, value, updated_at) VALUES ('manual_program', '41', 'now');",
            )
            .unwrap();
        session.build_director_now().unwrap();
        let mut b = Behind { ahead_ms: 0, got: Vec::new() };
        session.refill(&mut b, (0, 0));
        assert_eq!(session.pause_slot_now(), Some(Some(41)));
        assert_eq!(session.slot_name(41).as_deref(), Some("Nap"));
        assert_eq!(session.load_pause_held(), None);
        session.keep_pause_held(Some(Held { slot: 41, play: true }));
        let again = Session::open(&tmp, &tmp, 5).unwrap();
        assert_eq!(again.load_pause_held(), Some(Held { slot: 41, play: true }), "kept over a restart");
        again.keep_pause_held(None);
        assert_eq!(again.load_pause_held(), None);
        let _ = std::fs::remove_file(&tmp);
    }

    /// The likeness switch and the rank decay are read at open, reach a
    /// Director built later, and follow the page `[SPEC-FDR-012]`,
    /// `[SPEC-DIR-208]`.
    #[test]
    fn the_likeness_switch_and_the_decay_reach_the_director() {
        use crate::director::flavor::Similarity;
        let tmp = director_library_on_disk("likeness-decay");
        let store = PlayerStore::open(&tmp).unwrap();
        assert_eq!(store.load_director_similarity(), Similarity::Distance, "distance when never set");
        assert_eq!(store.load_rank_decay(), crate::director::library::RANK_DECAY, "0.91 when never set");
        store.save_director_similarity(Similarity::Direction).unwrap();
        store.save_rank_decay(0.95).unwrap();
        drop(store);
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        {
            let controls = session.controls();
            let c = controls.lock().unwrap();
            assert_eq!((c.director_similarity, c.rank_decay), (Some(Similarity::Direction), Some(0.95)), "read at open");
        }
        session.build_director_now().unwrap();
        let mut b = Behind { ahead_ms: 0, got: Vec::new() };
        session.refill(&mut b, (0, 0));
        let d = session.director.as_ref().unwrap();
        assert_eq!((d.similarity(), d.rank_decay()), (Similarity::Direction, 0.95));

        {
            let controls = session.controls();
            let mut c = controls.lock().unwrap();
            c.director_similarity = Some(Similarity::Distance);
            c.rank_decay = Some(0.88);
        }
        session.refill(&mut b, (0, 0));
        let d = session.director.as_ref().unwrap();
        assert_eq!((d.similarity(), d.rank_decay()), (Similarity::Distance, 0.88), "live");
        let _ = std::fs::remove_file(&tmp);
    }

    /// A slot can be held before the Director lands `[SPEC-DIR-185]`: the
    /// pickers' list, which `POST /programme/slot/:id` checks, comes from the
    /// store at open, not only from a Director.
    #[test]
    fn the_slots_can_be_held_before_the_director_lands() {
        let tmp = director_library_on_disk("slots-at-start");
        rusqlite::Connection::open(&tmp)
            .unwrap()
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS listener_programs (program_id INTEGER PRIMARY KEY,
                     name TEXT NOT NULL UNIQUE, start_time TEXT);
                 INSERT INTO listener_programs VALUES (4, 'Soft', '04:00'), (9, 'Bright', '9:00');",
            )
            .unwrap();
        let session = Session::open(&tmp, &tmp, 5).unwrap();
        assert!(session.director.is_none(), "no Director yet");
        let mut slots = session.controls().lock().unwrap().slots.clone();
        slots.sort();
        assert_eq!(slots, vec![(4, "Soft".into(), "04:00".into()), (9, "Bright".into(), "09:00".into())]);
        let _ = std::fs::remove_file(&tmp);
    }

    /// The player's first build at start leaves no rebuild stamp -- nothing
    /// changed, it simply had no Director -- and a rebuild after that does
    /// `[SPEC-DIR-109]`.
    #[test]
    fn only_a_rebuild_after_start_is_stamped() {
        let tmp = director_library_on_disk("stamp");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let stamp = |s: &Session| s.decisions.as_ref().unwrap().director_rebuilt_at();
        session.tend_rebuild(&Sounding(1)); // the first build, asked for by `open`
        assert!(session.rebuild.is_some(), "the first build started");
        assert_eq!(stamp(&session), None, "and left no stamp");

        session.rebuild = None;
        session.director = Some(crate::db::Library::open_split(&tmp, &tmp).unwrap().director().unwrap());
        session.controls.lock().unwrap().reload_requested = true;
        session.tend_rebuild(&Sounding(1));
        assert!(session.rebuild.is_some(), "a rebuild started");
        assert!(stamp(&session).is_some(), "and was stamped");
        let _ = std::fs::remove_file(&tmp);
    }

    /// The first half of the 2026-09-11 incident `[GDE-WRK-010]`. A passage
    /// leaves the queue when it is admitted to the mixer and does not reach
    /// `listener_play_history` until it crosses the counted threshold minutes
    /// later; a Director rebuilt in between reads neither, so the passage
    /// sounding *right now* looked as though it had never played.
    #[test]
    fn adopting_notes_the_sounding_passage_which_is_in_no_queue() {
        let tmp = director_library_on_disk("sounding");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();

        let before = lib.director().unwrap();
        assert!(
            before.weigh_all(unix_now()).iter().any(|(e, w)| e.passage_id == 3
                && w.is_eligible()),
            "passage 3 starts eligible, or the test proves nothing"
        );

        session.adopt(lib.director().unwrap(), &Sounding(3));
        let held = session
            .director
            .as_ref()
            .unwrap()
            .weigh_all(unix_now())
            .into_iter()
            .filter(|(e, w)| e.passage_id == 3 && !w.is_eligible())
            .count();
        assert_eq!(held, 1, "the sounding passage must be noted, not left un-suppressed");
        let _ = std::fs::remove_file(&tmp);
    }

    /// The fallback is still the answer when there is nothing to restore --
    /// a fresh image, or a library rescan that renumbered every saved id
    /// `[SPEC-DIR-230]`. Silence would be the worse answer `[REQ-PD-100]`.
    #[test]
    fn a_session_with_nothing_remembered_still_fills_its_queue() {
        let tmp = library_on_disk("empty");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let (mut engine, _h) = Engine::new(PathHandle::silent(), 5);
        session.prime(&mut engine);
        assert_eq!(engine.queued().count(), 5, "a station with no memory still plays");

        // And what it filled is written down, so the *next* start has
        // something to restore -- the save half of `[SPEC-DIR-225]`, which the
        // refill at the end of `prime` is responsible for.
        let queued: Vec<i64> = engine.queued().map(|e| e.passage_id).collect();
        assert_eq!(
            PlayerStore::open(&tmp).unwrap().load_queue(),
            queued,
            "the queue is remembered as it stands, not as it was asked for"
        );
        let _ = std::fs::remove_file(&tmp);
    }

    /// A passage renumbered away by a rescan `[SPEC-SC-095]` costs its own
    /// slot and nothing else: the rest of the remembered order survives, and
    /// the refill closes the gap.
    #[test]
    fn a_renumbered_passage_is_skipped_not_fatal() {
        let tmp = library_on_disk("gone");
        PlayerStore::open(&tmp).unwrap().save_queue(&[4, 999, 1]).unwrap();

        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let (mut engine, _h) = Engine::new(PathHandle::silent(), 5);
        session.prime(&mut engine);

        let queued: Vec<i64> = engine.queued().map(|e| e.passage_id).collect();
        assert_eq!(&queued[..2], &[4, 1], "the survivors keep their order");
        assert!(!queued.contains(&999));
        assert_eq!(queued.len(), 5, "and the refill makes the count up");
        let _ = std::fs::remove_file(&tmp);
    }

    /// A running Director takes a changed UTC offset without a rebuild
    /// `[SPEC-DIR-180]` -- the daylight-saving case, where it used to keep the
    /// offset it was built with until the player restarted.
    #[test]
    fn a_changed_utc_offset_reaches_the_running_director() {
        let Some(os) = crate::director::programme::os_utc_offset_minutes() else {
            return; // nothing to prove on a platform this cannot ask
        };
        let tmp = director_library_on_disk("utc");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        session.director.as_mut().unwrap().programme_mut().utc_offset_minutes = os + 60;

        session.apply_utc_offset();

        assert_eq!(session.director.as_ref().unwrap().programme().utc_offset_minutes, os);
        let _ = std::fs::remove_file(&tmp);
    }

    /// A backend that says what it is told to: what became of passages, and
    /// nothing queued or sounding.
    #[derive(Default)]
    struct Scripted {
        dropped: Vec<i64>,
        outcomes: Vec<Outcome>,
    }

    impl Playback for Scripted {
        fn capabilities(&self) -> crate::playback::Capabilities {
            crate::playback::Capabilities::FULL
        }
        fn enqueue(&mut self, _e: crate::queue::QueueEntry) {}
        fn queued_ids(&self) -> Vec<i64> {
            Vec::new()
        }
        fn queued_ms(&self) -> u64 {
            0
        }
        fn shortfall(&self) -> usize {
            0
        }
        fn take_dropped(&mut self) -> Vec<i64> {
            std::mem::take(&mut self.dropped)
        }
        fn take_outcomes(&mut self) -> Vec<Outcome> {
            std::mem::take(&mut self.outcomes)
        }
        fn resume_at(&mut self, _position_ms: u64) {}
        fn tick(&mut self) -> usize {
            0
        }
        fn is_shutdown(&self) -> bool {
            false
        }
    }
    impl crate::switch::FadeOut for Scripted {
        fn fade_out(&mut self, _ms: u64) -> crate::switch::Stopped {
            crate::switch::Stopped::Cut
        }
    }
    impl crate::switch::Publish for Scripted {
        fn publish(&mut self, _p: &crate::switch::Published<'_>) {}
    }
    impl crate::switch::Progress for Scripted {
        fn head_position(&self) -> Option<(i64, u64)> {
            None
        }
    }

    /// What is heard while a Director is built reaches it when it lands
    /// `[REQ-PD-112]`. The build read the history before the skip and the
    /// play below were heard -- here, they were never written at all, which
    /// is the same thing to a Director built from it -- and without the
    /// replay the new one offered both again at once.
    #[test]
    fn what_is_heard_while_a_director_builds_reaches_it() {
        let tmp = director_library_on_disk("heard");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        let now = unix_now();
        let eligible = |s: &Session, id: i64| {
            s.director.as_ref().unwrap().weigh_all(now).iter()
                .any(|(e, w)| e.passage_id == id && w.is_eligible())
        };
        let (tx, rx) = std::sync::mpsc::channel();
        session.rebuild = Some(rx);
        let mut b = Scripted::default();
        b.outcomes.push(Outcome::Rejected {
            passage: 1, kind: crate::db::Rejection::Skip, mbid: Some("rec-a".into()), at: now,
        });
        b.outcomes.push(Outcome::Played { passage: 3 });
        session.hear_outcomes(&mut b, now);

        // The build lands, from a history that has neither.
        tx.send(Ok(Box::new(lib.director().unwrap()))).unwrap();
        session.tend_rebuild(&b);
        assert!(session.rebuild.is_none(), "it landed");
        assert!(!eligible(&session, 1), "the skip heard while it built holds the song out");
        assert!(!eligible(&session, 3), "and the play heard while it built rotates it");
        assert!(session.heard.is_empty(), "the player writes what it hears, so nothing is kept after");
        let _ = std::fs::remove_file(&tmp);
    }

    /// The running Director hears what becomes of each passage as it happens
    /// `[REQ-PD-112]`, `[SPEC-PLAY-050]`, and ends where a Director rebuilt
    /// from what the backend wrote would be. Until 2026-10-08 a skip kept its
    /// queueing marks and opened no window until the next rebuild, and a
    /// person's pick marked nothing.
    #[test]
    fn the_running_director_hears_each_outcome_as_it_happens() {
        let tmp = director_library_on_disk("outcomes");
        // A second passage by art-1, to show the artist mark come and go.
        let c = rusqlite::Connection::open(&tmp).unwrap();
        c.execute_batch(
            "INSERT INTO passages VALUES (5,1,'radio',0,180000,0,0,0.0,20,20,'exponential','exponential');
             INSERT INTO passage_recordings VALUES (5,'rec-d',1.0);
             INSERT INTO recording_artists VALUES ('rec-d','art-1');
             CREATE TABLE listener_rejections (rejection_id INTEGER PRIMARY KEY,
                 rejected_at INTEGER, kind TEXT, passage_uid TEXT, mbid TEXT,
                 heard_ms INTEGER, span_ms INTEGER);",
        )
        .unwrap();
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        let now = unix_now();
        let eligible = |s: &Session, id: i64| {
            s.director.as_ref().unwrap().weigh_all(now).iter()
                .any(|(e, w)| e.passage_id == id && w.is_eligible())
        };
        let mut b = Scripted::default();

        // The Director queues 1; art-1's other passage is held by rotation.
        session.mark(1, now);
        assert!(!eligible(&session, 5), "queued 1 holds its artist");
        // It is skipped: the artist mark goes, and 1 is held by its window.
        b.outcomes.push(Outcome::Rejected {
            passage: 1, kind: crate::db::Rejection::Skip, mbid: Some("rec-a".into()), at: now,
        });
        session.hear_outcomes(&mut b, now);
        assert!(eligible(&session, 5), "a skip earns no artist mark");
        assert!(!eligible(&session, 1), "and its window starts at once");

        // A person queues 2: marked like a Director's pick, then taken back out.
        b.outcomes.push(Outcome::Queued { passage: 2 });
        session.hear_outcomes(&mut b, now);
        assert!(!eligible(&session, 2), "a person's pick is coming, and rotation knows");
        b.dropped.push(2);
        session.hear_outcomes(&mut b, now);
        assert!(eligible(&session, 2), "their change of mind leaves nothing behind");

        // The Director queues 3 and it plays: the mark stays as the play.
        session.mark(3, now);
        b.outcomes.push(Outcome::Played { passage: 3 });
        session.hear_outcomes(&mut b, now);
        assert!(!eligible(&session, 3));
        assert_eq!(session.director.as_ref().unwrap().open_marks(), 0, "everything judged");
        assert!(session.notes.is_empty());

        // What a backend wrote for that session, read by a fresh Director.
        c.execute("INSERT INTO listener_rejections (rejected_at, kind, passage_uid, mbid)
                   VALUES (?1, 'skip', printf('%032x', 1), 'rec-a')", [now]).unwrap();
        c.execute("INSERT INTO listener_play_history (played_at, passage_uid, mbid)
                   VALUES (?1, printf('%032x', 3), 'rec-c')", [now]).unwrap();
        let rebuilt = lib.director().unwrap();
        let shape = |d: &Director| -> Vec<(i64, bool)> {
            d.weigh_all(now).iter().map(|(e, w)| (e.passage_id, w.is_eligible())).collect()
        };
        assert_eq!(shape(session.director.as_ref().unwrap()), shape(&rebuilt),
                   "the running Director agrees with one rebuilt from the history");
        drop(c);
        let _ = std::fs::remove_file(&tmp);
    }

    /// `[REQ-PD-112]` A passage the incoming side dropped before a handoff --
    /// while it was not live, so the loop, which reads only the live side, never
    /// heard -- gives its queueing mark back at the handoff. Until 2026-10-14
    /// `carry_queue` took that drop and threw it away, and the mark stood.
    #[test]
    fn a_drop_waiting_on_the_incoming_side_is_uncounted_at_the_handoff() {
        let tmp = director_library_on_disk("handoff-drop");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        let now = unix_now();
        session.mark(1, now);
        assert_eq!(session.director.as_ref().unwrap().open_marks(), 1, "1 is queued, and marked");

        let mut sw = crate::switch::Switching::new(Box::new(Scripted::default()));
        sw.attach_guest(Box::new(Scripted { dropped: vec![1], ..Default::default() }));
        let h = session.hand_over_seamless(&mut sw, crate::switch::Side::Guest, 0, 0).unwrap();
        assert_eq!(h.carried.earlier, vec![1], "the earlier drop is handed back");
        assert_eq!(session.director.as_ref().unwrap().open_marks(), 0, "and its mark is given back");
        let _ = std::fs::remove_file(&tmp);
    }

    /// A mark whose passage has gone from sight with no word of it is settled
    /// after `NOTE_GRACE`, so the map cannot grow for the life of the process.
    #[test]
    fn a_mark_with_no_word_is_settled_after_the_grace() {
        let tmp = director_library_on_disk("grace");
        let mut session = Session::open(&tmp, &tmp, 5).unwrap();
        let lib = crate::db::Library::open_split(&tmp, &tmp).unwrap();
        session.director = Some(lib.director().unwrap());
        let now = unix_now();
        session.mark(1, now);
        let b = Scripted::default();
        session.settle_unseen(&b);
        assert_eq!(session.notes.len(), 1, "unseen, but not for long yet");
        session.notes.get_mut(&1).unwrap().unseen_since =
            Some(std::time::Instant::now() - NOTE_GRACE);
        session.settle_unseen(&b);
        assert!(session.notes.is_empty());
        assert_eq!(session.director.as_ref().unwrap().open_marks(), 0);
        let _ = std::fs::remove_file(&tmp);
    }

    /// The Director fixture, with every hard rule represented: 1 played just
    /// now (rotation only), 2 held `[SPEC-HOLD-010]`, 3 skipped just now
    /// `[SPEC-PLAY-050]`, 5 a children's recording under the occasion floor
    /// `[SPEC-DIR-134]`, 6 never played. Opened as a session.
    fn every_rule(name: &str) -> (std::path::PathBuf, Session, i64) {
        let tmp = director_library_on_disk(name);
        let now = unix_now();
        let c = rusqlite::Connection::open(&tmp).unwrap();
        c.execute_batch(
            "ALTER TABLE passages ADD COLUMN director_hold TEXT;
             UPDATE passages SET director_hold = 'damaged' WHERE passage_id = 2;
             INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, lead_in_ms,
                 lead_out_ms, gain_db) VALUES (5,1,'radio',0,180000,0,0,0.0),
                                              (6,1,'radio',0,180000,0,0,0.0);
             INSERT INTO passage_recordings VALUES (5,'rec-e',1.0),(6,'rec-f',1.0);
             INSERT INTO recording_artists VALUES ('rec-e','art-5'),('rec-f','art-6');
             INSERT INTO listener_occasions VALUES ('user.childrens','childrens','step');
             INSERT INTO listener_occasion_points VALUES ('user.childrens','childrens',1,1,0.000001);
             INSERT INTO flavor VALUES ('recording','rec-e','user.childrens','childrens',
                 1.0,'inherited:mulib',NULL);
             CREATE TABLE listener_rejections (rejection_id INTEGER PRIMARY KEY,
                 rejected_at INTEGER, kind TEXT, passage_uid TEXT, mbid TEXT,
                 heard_ms INTEGER, span_ms INTEGER);",
        )
        .unwrap();
        c.execute("INSERT INTO listener_rejections (rejected_at, kind, passage_uid, mbid)
                   VALUES (?1, 'skip', printf('%032x', 3), 'rec-c')", [now]).unwrap();
        let session = Session::open(&tmp, &tmp, 5).unwrap();
        c.execute("INSERT INTO listener_play_history (played_at, passage_uid, mbid)
                   VALUES (?1, printf('%032x', 1), 'rec-a')", [now]).unwrap();
        (tmp, session, now)
    }

    /// The no-Director fill keeps a passage without flavor for the last
    /// resort too `[SPEC-DIR-147]`: 6 has none and has never played, 1 has
    /// flavor and played just now, and 1 still comes first every time -- the
    /// longest-unplayed preference ranks within a tier, never across them.
    #[test]
    fn the_fallback_draws_a_passage_without_flavor_last() {
        let (tmp, mut session, now) = every_rule("fallback-flavor");
        rusqlite::Connection::open(&tmp)
            .unwrap()
            .execute_batch("INSERT INTO flavor VALUES ('recording','rec-a','x','hi',0.5,'test',NULL);")
            .unwrap();
        let suppress = (crate::SKIP_SUPPRESS_H, crate::DEQUEUE_SUPPRESS_H);
        for _ in 0..20 {
            let one = session.lib.fallback_radio(1, now, suppress, &[], &mut session.rng).unwrap();
            assert_eq!(one[0].passage_id, 1, "the passage with flavor before the one without");
        }
        let both = session.lib.fallback_radio(10, now, suppress, &[], &mut session.rng).unwrap();
        assert_eq!(both.iter().map(|e| e.passage_id).collect::<Vec<_>>(), vec![1, 6],
                   "and the one without only once the others run out");
        let _ = std::fs::remove_file(&tmp);
    }

    /// With no Director yet, the library's fill keeps every rule but rotation
    /// (the maintainer, 2026-10-08) -- where `random_radio`, until then,
    /// drew from every radio passage -- and favours the longest unplayed.
    #[test]
    fn the_fallback_without_a_director_keeps_every_rule_but_rotation() {
        let (tmp, mut session, now) = every_rule("fallback-lib");
        let suppress = (crate::SKIP_SUPPRESS_H, crate::DEQUEUE_SUPPRESS_H);
        let all = session.lib.fallback_radio(10, now, suppress, &[], &mut session.rng).unwrap();
        let mut ids: Vec<i64> = all.iter().map(|e| e.passage_id).collect();
        ids.sort_unstable();
        assert_eq!(ids, vec![1, 6], "not held, not declined, not children's, not the album");
        for _ in 0..20 {
            let one = session.lib.fallback_radio(1, now, suppress, &[], &mut session.rng).unwrap();
            assert_eq!(one[0].passage_id, 6, "the never-played over the one played just now");
        }
        let rest = session.lib.fallback_radio(10, now, suppress, &[6], &mut session.rng).unwrap();
        assert_eq!(rest.iter().map(|e| e.passage_id).collect::<Vec<_>>(), vec![1],
                   "nothing already queued");
        let _ = std::fs::remove_file(&tmp);
    }

    /// With every eligible passage blocked by rotation, the Director sets
    /// rotation aside and nothing else `[REQ-PD-100]`.
    #[test]
    fn the_director_sets_aside_rotation_and_nothing_else() {
        let (tmp, mut session, now) = every_rule("fallback-dir");
        let c = rusqlite::Connection::open(&tmp).unwrap();
        c.execute("INSERT INTO listener_play_history (played_at, passage_uid, mbid)
                   VALUES (?1, printf('%032x', 6), 'rec-f')", [now]).unwrap();
        let d = crate::db::Library::open_split(&tmp, &tmp).unwrap().director().unwrap();
        assert!(d.decide(now, &mut session.rng, &[], None).is_none(),
                "everything eligible is blocked, or this proves nothing");
        for _ in 0..30 {
            let pick = d.decide_relaxed(now, &mut session.rng, &[]).expect("a repeat over silence");
            assert!([1, 6].contains(&pick.entry.passage_id), "picked {}", pick.entry.passage_id);
            assert!(pick.why.stages.starts_with("fallback"), "and the panel says so");
        }
        assert!(d.decide_relaxed(now, &mut session.rng, &[1, 6]).is_none(),
                "nothing queued twice, and no hard rule relaxed to fill the gap");
        drop(c);
        let _ = std::fs::remove_file(&tmp);
    }

    /// Flow follows the queue's tail, and with an empty queue the passage on
    /// air `[SPEC-DIR-160]` -- the depth-1 case, where every pick used to be
    /// made with nothing to follow.
    #[test]
    fn flow_follows_the_queue_and_then_what_is_on_air() {
        assert_eq!(flow_tail(&[4, 7], Some(2)), Some(7), "the queue's tail first");
        assert_eq!(flow_tail(&[], Some(2)), Some(2), "nothing queued: what is on air");
        assert_eq!(flow_tail(&[], None), None, "the very first pick follows nothing");
    }
}
