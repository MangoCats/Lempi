//! The player as a library: start it, command it, read it, stop it
//! `[GDE-HST-040]`.
//!
//! **Until 2026-09-25 this was `lempi`'s `main`** -- about three hundred lines of
//! wiring in a binary, which no test could reach and no other host could call.
//! The MPD naming fault fixed in `e899a67` lived in exactly that code, and
//! nothing tested it, because it sat in the binary's wiring rather than here.
//! Now `lempi` resolves its command line into a [`Config`] and calls
//! [`Player::start`]; a phone's JNI layer would do the same with a settings
//! screen in place of a command line `[GDE-HST-320]`.
//!
//! Decisions it carries, from GUIDE033 §6:
//!
//! * **The library owns its async runtime** `[GDE-HST-300]`, built inside
//!   `start`. A JNI caller has no runtime to lend, and a binary that kept
//!   `#[tokio::main]` while this built another would nest them, which tokio
//!   refuses -- so `lempi` is a plain `fn main` now.
//! * **The web server starts only when configured** `[GDE-HST-310]`: `lempi`
//!   passes a port, a native-UI phone would pass none, a WebView phone
//!   localhost -- so the WebView question `[GDE-AND-060]` does not block this.
//! * **Configuration arrives resolved** `[GDE-HST-320]`. The four option layers
//!   stay in `cli`, with the binaries.
//!
//! **Threads.** The engine is built and ticked on one thread it never leaves,
//! because `cpal`'s stream is not `Send` on every backend; the web server and
//! the echo client run on the runtime and reach playback only through
//! [`EngineHandle`] `[REQ-VIS-140]`. The backup and tag-scan threads are
//! optional, and the backup one ends when the player is shut down rather than
//! sleeping out its hour.
//!
//! **`station` does not use this, deliberately.** It is a finite harness -- a
//! fixed set, a queue listing, a stop when idle, an underrun count -- and a
//! never-idle radio host would change what it tests. It already shares what is
//! shared, through [`Session`], `path` and [`Engine`].
#![deny(clippy::print_stdout, clippy::print_stderr)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::engine::{Command, Engine, EngineHandle, PlayerState};
use crate::session::{Controls, Explanations, Session, SharedControls};
use crate::BUFFER_FRAMES;

/// How far ahead of the outgoing side the incoming one is told to start
/// `[SPEC-BK-065]`.
///
/// It begins in a moment rather than now, so handing it the position as of
/// *now* would replay that moment. MPD was measured at 14-27 ms from the
/// command to its first frame `[SPEC-BK-055]`; the rest of this is the fade
/// the outgoing side is still running through. Small enough that being wrong
/// by all of it is a fraction of a second of music, in one direction or the
/// other, once.
const HANDOFF_LEAD_MS: u64 = 250;

/// Everything a player needs, already resolved `[GDE-HST-320]` -- the one
/// list of what a player is started with.
#[derive(Debug, Clone)]
pub struct Config {
    /// The listener-side database: plays, preferences, programmes.
    pub listener: PathBuf,
    /// The catalogue-side database: a separate file on every installation,
    /// all of which are split `[IMPL-DBSPLIT-025]`.
    pub library: PathBuf,
    /// Passages kept queued ahead.
    pub depth: usize,
    /// A case-insensitive substring of the output device's name; `None` for
    /// the default device.
    pub device: Option<String>,
    /// This node's calibrated presentation offset, in frames; 0 when unknown.
    pub echo_offset_frames: u64,
    /// The smallest presentation offset in the fleet, in frames; 0 when unknown.
    pub echo_fleet_min_frames: u64,
    /// The device's nominal rate, for the echo client's frame arithmetic.
    pub echo_rate: u32,
    /// The node to follow, seeded into the stored setting `[SPEC-ECHO-010]`.
    /// Ignored in a build without `echo-client`; the caller says so.
    pub follow: Option<String>,
    /// An MPD instance to attach as a guest backend `[SPEC-BK-020]`. Honoured
    /// only in a build with `mpd`.
    pub mpd_addr: Option<String>,
    /// That MPD's `music_directory`.
    pub mpd_root: Option<String>,
    /// The web UI's port; `None` for no server at all `[GDE-HST-310]`.
    pub web_port: Option<u16>,
    /// Also serve on :80, best-effort, where the process may bind it `[SPEC034]`.
    pub also_port_80: bool,
    /// Serve on the loopback address only. An appliance serves its LAN; a
    /// phone must not, since every app on it can reach a port on any address
    /// the phone has `[REQ-AND-160]`.
    pub web_loopback_only: bool,
    /// A secret every web request must carry, made anew by the host at each
    /// launch `[REQ-AND-160]` -- see `web::access`. `None` asks for nothing:
    /// the appliance's LAN UI. Never logged.
    pub web_secret: Option<String>,
    /// Lempi may write its own files beside the audio -- the lyrics sidecar
    /// `[REQ-VIS-220]`. An appliance's library is Lempi's to annotate; a
    /// phone's music is shared with other apps, and Lempi's files stay in its
    /// private storage `[REQ-AND-200]`. False refuses the setting's route,
    /// hides it in the skin, and never runs the generation.
    pub writes_beside_audio: bool,
    /// A person may save lyrics on this host `[SPEC-LYR-215]`. A phone may
    /// not: it shows what the household saved, which the hub sends it
    /// `[REQ-AND-203]`. False refuses the save route and hides the editor's
    /// link in the skin.
    pub edits_lyrics: bool,
    /// Snapshot the listener database now and hourly `[REQ-LIB-160]`.
    pub backup: bool,
    /// Read the files' own tags in the background, for browsing by album.
    pub tag_scan: bool,
    /// Read every file back against its recorded hash, slowly, and withhold
    /// one that is not what it was `[GDE-INT-130]`.
    pub integrity_check: bool,
    /// Come up paused, whatever the listener's state says it was doing when it
    /// last stopped: a player started to take part in a sync, not to play
    /// `[SPEC-STAR-101]`. False resumes as it always has.
    pub paused: bool,
}

/// What stopped a running player.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ended {
    /// The engine's tick loop ended.
    Engine,
    /// The web server stopped serving.
    Web,
    /// Nothing stopped: Windows has refused the output long enough that a new
    /// process is the remedy `[GDE-HST-230]`. The player is still running;
    /// restarting it is the caller's to do, or not.
    Refused,
}

/// Why a player could not be started.
#[derive(Debug)]
pub enum StartError {
    /// The async runtime, or the engine's thread, could not be created.
    Spawn(std::io::Error),
    /// The session could not be opened -- the library or the store.
    Engine(String),
    /// The engine thread went away before reporting either way.
    EngineGone,
    /// The web UI's port could not be bound.
    Listen { addr: SocketAddr, error: std::io::Error },
    /// A web secret too short to be one `[REQ-AND-160]`. Refused before
    /// anything starts: a guessable key is worse than a visible absence of one.
    WeakSecret { len: usize },
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StartError::Spawn(e) => write!(f, "cannot start the player's threads: {e}"),
            StartError::Engine(e) => write!(f, "{e}"),
            StartError::EngineGone => write!(f, "engine failed to start"),
            StartError::Listen { addr, error } => write!(f, "cannot listen on {addr}: {error}"),
            StartError::WeakSecret { len } => write!(
                f,
                "the web secret is {len} characters; at least {} are needed",
                crate::web::access::MIN_SECRET_LEN
            ),
        }
    }
}

impl std::error::Error for StartError {}

/// A running player.
pub struct Player {
    handle: Arc<EngineHandle>,
    /// The intent cells the playback thread reads, for what is not an engine
    /// command: Rew, whose history row is resolved there `[SPEC-REW-010]`.
    controls: SharedControls,
    runtime: Option<tokio::runtime::Runtime>,
    ended: Receiver<Ended>,
    /// Dropped to end the backup thread's hourly wait.
    _stop_background: Sender<()>,
    _stop_scrub: Sender<()>,
    _stop_avrcp: AvrcpStopper,
}

/// Signals the AVRCP background worker to terminate when dropped.
struct AvrcpStopper(Arc<std::sync::atomic::AtomicBool>);

impl Drop for AvrcpStopper {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Sends `Ended` when dropped -- at the end of a thread's work, and during an
/// unwind if it panics, so a waiter always learns the thread is gone.
struct Signal(Sender<Ended>, Ended);

impl Drop for Signal {
    fn drop(&mut self) {
        let _ = self.0.send(self.1);
    }
}

type Started = Result<(EngineHandle, Explanations, SharedControls), String>;

impl Player {
    /// Start a player: its background threads, its engine, and -- if asked --
    /// its web UI. Returns once the engine is primed and the port is bound.
    pub fn start(cfg: Config) -> Result<Player, StartError> {
        if let Some(s) = &cfg.web_secret {
            if s.len() < crate::web::access::MIN_SECRET_LEN {
                return Err(StartError::WeakSecret { len: s.len() });
            }
        }
        // Before anything here opens the listener `[SPEC-STAR-107]`: the mode
        // changes only while no connection holds the file. **Said whatever it
        // finds**, and none of it changes whether the player starts. Until
        // 2026-11-13 a file already WAL, and one not there, said nothing --
        // so a start that checked looked like a build that does not, and a
        // mistyped path like a listener in order (CLAUDE.md section 5).
        let at = cfg.listener.display();
        match crate::db::ensure_listener_wal(&cfg.listener) {
            Ok(Some((was, now))) if now == "wal" && was == "wal" => {
                tracing::info!("listener: {at} is in WAL mode [SPEC-STAR-107]");
            }
            Ok(Some((was, now))) if now == "wal" => {
                tracing::info!("listener: {at} was in {was} journal mode, now WAL [SPEC-STAR-107]");
            }
            Ok(Some((was, _))) => tracing::warn!(
                "listener: {at} is in {was} journal mode and SQLite would not change it -- something else \
                 holds it. A long read there refuses every write until it is WAL [SPEC-STAR-107]"
            ),
            Ok(None) => tracing::info!(
                "listener: no file at {at} yet; the player makes one, in WAL mode [SPEC-STAR-107]"
            ),
            Err(e) => tracing::warn!(
                "listener: {at}: its journal mode could not be set to WAL ({e}). \
                 A long read there refuses every write until it is [SPEC-STAR-107]"
            ),
        }
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .map_err(StartError::Spawn)?;

        // A restore staged from the Backups page goes back now, before the
        // backup thread or the session opens the listener file, and at most
        // once `[REQ-LIB-160]`.
        if let Some(o) = crate::backup::apply_staged(&cfg.listener, &cfg.library) {
            if o.restored {
                tracing::info!("restore: {}", o.said);
            } else {
                tracing::warn!("restore: {}", o.said);
            }
        }

        let (stop_background, stopped) = channel::<()>();
        if cfg.backup {
            spawn_backup(cfg.listener.clone(), stopped);
        }
        if cfg.tag_scan {
            spawn_tag_scan(cfg.library.clone());
        }

        let (ended_tx, ended) = channel::<Ended>();
        let (tx, rx) = sync_channel::<Started>(1);
        // Measured once, here, off the engine's thread, and stated
        // `[GDE-HST-360]`: which host controls the page will offer.
        let (mut capabilities, why_not) = crate::web::capabilities::Capabilities::detect();
        capabilities.writes_beside_audio = cfg.writes_beside_audio;
        capabilities.edits_lyrics = cfg.edits_lyrics;
        capabilities.power = crate::power::available();
        tracing::info!("{}", capabilities.describe(&why_not));
        let power_off_allowed = capabilities.power_off;

        let setup = EngineSetup {
            db: cfg.listener.clone(),
            library: cfg.library.clone(),
            depth: cfg.depth,
            device: cfg.device.clone(),
            mpd_addr: cfg.mpd_addr.clone(),
            mpd_root: cfg.mpd_root.clone(),
            writes_beside_audio: cfg.writes_beside_audio,
            paused: cfg.paused,
            power_off_allowed,
            ended: ended_tx.clone(),
        };
        let signal = Signal(ended_tx.clone(), Ended::Engine);
        std::thread::Builder::new()
            .name("lempi-engine".into())
            .spawn(move || {
                let _signal = signal;
                engine_thread(setup, tx)
            })
            .map_err(StartError::Spawn)?;

        let (handle, why, controls) = match rx.recv() {
            Ok(Ok((h, why, c))) => (Arc::new(h), why, c),
            Ok(Err(e)) => return Err(StartError::Engine(e)),
            Err(_) => return Err(StartError::EngineGone),
        };
        // Its own stop: the sender lives as long as the backup's does.
        let (stop_scrub, scrub_stopped) = channel::<()>();
        if cfg.integrity_check {
            // On a shared radio, the music and a transfer first
            // `[GDE-INT-137]` `[GDE-INT-138]`.
            let give_way = {
                let h = handle.clone();
                let (bluetooth, l, b) = (capabilities.bluetooth, cfg.listener.clone(), cfg.library.clone());
                crate::scrub::GiveWay {
                    playing: Box::new(move || h.snapshot().playing),
                    transfer: Box::new(crate::web::transfer_in_force),
                    shared_radio: Box::new(move || crate::radio::shares_radio(bluetooth, &l, &b)),
                }
            };
            crate::scrub::spawn(cfg.listener.clone(), cfg.library.clone(), controls.clone(), give_way, scrub_stopped);
        }
        // The supply, watched beside the audio it can disturb [APP-PWR-010].
        // Does nothing where there is no voltage monitor to read.
        {
            let h = handle.clone();
            crate::power::spawn(move || h.snapshot().underrun_samples);
        }

        // Absent is not zero `[GOV-SRC-040]`: with no roster figures this node
        // fills its ring to capacity, which is right for a node playing alone
        // and for whichever node holds the fleet's smallest offset. Only a node
        // told both numbers holds anything back.
        if cfg.echo_offset_frames > 0 && cfg.echo_fleet_min_frames > 0 {
            tracing::info!(
                "echo-depth: offset={} fleet-min={}, holding {} frames of ring back",
                cfg.echo_offset_frames,
                cfg.echo_fleet_min_frames,
                cfg.echo_offset_frames.saturating_sub(cfg.echo_fleet_min_frames)
            );
            handle.send(Command::SetEchoDepth {
                own_offset_frames: cfg.echo_offset_frames,
                fleet_min_offset_frames: cfg.echo_fleet_min_frames,
            });
        }
        // The follow setting is seeded rather than replaced: the control is the
        // settings panel `[SPEC-ECHO-010]`, and a start-up value that silently
        // overrode what a listener chose would be worse than none. The client
        // is always spawned, even with nothing to follow, because which node to
        // follow can change at any moment.
        #[cfg(feature = "echo-client")]
        {
            if let Some(host) = cfg.follow.clone() {
                handle.send(Command::SetEchoFollow(host));
            }
            runtime.spawn(crate::echo_client::run(
                crate::echo_client::Following {
                    timing: crate::echo::NodeTiming {
                        presentation_offset_frames: cfg.echo_offset_frames,
                        rate: cfg.echo_rate,
                    },
                    db: cfg.listener.clone(),
                    library: cfg.library.clone(),
                },
                handle.clone(),
            ));
        }

        if let Some(port) = cfg.web_port {
            let ui = crate::web::Ui {
                handle: handle.clone(),
                why,
                controls: controls.clone(),
                db: cfg.listener.clone(),
                library: cfg.library.clone(),
                capabilities,
                web_loopback_only: cfg.web_loopback_only,
            };
            // The mesh pairing window `[SPEC-SEC-100]`: cache its length.
            // The button's handler is installed first thing in `main`
            // `[SPEC-NSH-160]`. Loopback-only hosts do not use the window.
            if !cfg.web_loopback_only {
                if let Ok(store) = crate::db::PlayerStore::open_split(&cfg.listener, &cfg.library) {
                    crate::pairing::set_window_secs(store.load_pairing_window_secs());
                }
                // The boot window `[SPEC-NSH-170]`: said either way, so a node
                // that did not open one says why rather than staying silent.
                let enrolled = crate::membership::enrolled(&cfg.listener);
                let window = crate::pairing::window_secs();
                match crate::pairing::machine_uptime_secs() {
                    _ if enrolled => {}
                    Some(up) => match crate::pairing::boot_window_secs(up, enrolled, window) {
                        0 => tracing::info!(
                            "pairing: in no mesh; the machine booted {up}s ago, past the {window}s boot window -- \
                             press the pair button to enrol `[SPEC-NSH-170]`"),
                        secs => {
                            crate::pairing::open_for(secs);
                            tracing::info!(
                                "pairing: in no mesh and the machine booted {up}s ago -- window open for {secs}s \
                                 `[SPEC-NSH-170]`");
                        }
                    },
                    None => tracing::info!(
                        "pairing: in no mesh; machine uptime is unreadable here, so no boot window -- \
                         press the pair button to enrol `[SPEC-NSH-170]`"),
                }
                // Trusted networks: recorded on the first start that has none,
                // and said either way `[SPEC-NSH-185]`.
                tracing::info!("{}", crate::trust::seed_at_start(&cfg.listener, &cfg.library));
            }
            let app = crate::web::access::guard(crate::web::router(ui), cfg.web_secret.as_deref());
            let app = crate::web::access::origin_guard(app);
            let ip = if cfg.web_loopback_only { [127, 0, 0, 1] } else { [0, 0, 0, 0] };
            let addr = SocketAddr::from((ip, port));
            let listener = match runtime.block_on(tokio::net::TcpListener::bind(addr)) {
                Ok(l) => l,
                Err(error) => {
                    // Started, and now refused: stop the engine rather than
                    // leave it playing behind an error its caller will exit on.
                    handle.send(Command::Shutdown);
                    let _ = wait_for_engine(&ended, Duration::from_secs(5));
                    return Err(StartError::Listen { addr, error });
                }
            };
            tracing::info!(
                "web UI on http://localhost:{port}/{}{}",
                if cfg.web_loopback_only { " (loopback only)" } else { "" },
                if cfg.web_secret.is_some() { " (launch key required)" } else { "" }
            );

            // Also on :80, best-effort `[SPEC034]` -- reachable as plain
            // `http://lempi/` once `setcap cap_net_bind_service` lets this
            // otherwise-unprivileged process bind it. Expected to fail wherever
            // that has not been done, and that failure is one line, never
            // fatal: the port above is what everything else depends on.
            if cfg.also_port_80 && port != 80 {
                let addr80 = SocketAddr::from((ip, 80));
                match runtime.block_on(tokio::net::TcpListener::bind(addr80)) {
                    Ok(listener80) => {
                        let app80 = app.clone();
                        runtime.spawn(async move {
                            if let Err(e) = axum::serve(listener80, app80).await {
                                tracing::error!("port 80 server: {e}");
                            }
                        });
                        tracing::info!("also on http://localhost/ (port 80)");
                    }
                    Err(e) => {
                        tracing::info!("not also listening on :80 ({e}) -- port {port} still works");
                    }
                }
            }

            // The main server ending ends the player's wait, as it ended
            // `lempi`'s `main` before this was a library: a player still
            // sounding behind a UI that has gone is the fault `[PI3-API-030]`
            // names, and a restart is the remedy systemd already applies.
            let web_ended = Signal(ended_tx.clone(), Ended::Web);
            runtime.spawn(async move {
                let _signal = web_ended;
                if let Err(e) = axum::serve(listener, app).await {
                    tracing::error!("server: {e}");
                }
            });

            // Being found `[SPEC050]`: only where the UI serves the network. A
            // phone serves loopback alone, and is never a candidate anyone
            // should see; it looks for hubs, it does not answer.
            if !cfg.web_loopback_only {
                match crate::discovery::identity(&cfg.listener) {
                    Ok(me) => {
                        runtime.spawn(crate::discovery::serve(me, cfg.listener.clone(), cfg.library.clone(), port));
                    }
                    Err(e) => tracing::warn!("discovery: no node identity, so not answering: {e}"),
                }
                // The picture frame on this machine's own screen `[SPEC068]`;
                // a phone, on loopback alone, has none `[SPEC-PIC-140]`.
                crate::frame::init(&cfg.listener, &cfg.library, port);
            }
        }
        drop(ended_tx);

        let stop_avrcp = Arc::new(std::sync::atomic::AtomicBool::new(false));
        #[cfg(all(target_os = "linux", feature = "appliance"))]
        {
            crate::avrcp::spawn(handle.clone(), stop_avrcp.clone());
        }

        Ok(Player {
            handle,
            controls,
            runtime: Some(runtime),
            ended,
            _stop_background: stop_background,
            _stop_scrub: stop_scrub,
            _stop_avrcp: AvrcpStopper(stop_avrcp),
        })
    }

    /// The engine's control surface, for anything that commands it directly.
    pub fn handle(&self) -> Arc<EngineHandle> {
        self.handle.clone()
    }

    /// Send the engine a command: play, pause, skip, a volume, and the rest.
    pub fn command(&self, c: Command) {
        self.handle.send(c);
    }

    /// What the engine last published.
    pub fn state(&self) -> PlayerState {
        self.handle.snapshot()
    }

    /// Press Rew `[SPEC-REW-010]`. Asked, not done: the playback thread takes
    /// it on its next pass, and refuses it there if Rew is disabled.
    pub fn rewind(&self) {
        if let Ok(mut c) = self.controls.lock() {
            c.rewind_requested = true;
        }
    }

    /// Whether Rew can be pressed now, and why not `[SPEC-REW-060]`.
    pub fn rewind_view(&self) -> crate::rewind::RewindView {
        self.controls.lock().map(|c| c.rewind.clone()).unwrap_or_default()
    }

    /// Write the resume point and settings now -- what a phone's `onStop` asks.
    pub fn persist(&self) {
        self.command(Command::Persist);
    }

    /// Block until the engine or the web server stops, and say which -- or
    /// until the output has been refused long enough to want a restart
    /// ([`Ended::Refused`]), after which it may be called again.
    pub fn wait(&self) -> Ended {
        self.ended.recv().unwrap_or(Ended::Engine)
    }

    /// Stop the engine, then the runtime. Returns whether the engine stopped
    /// within five seconds.
    ///
    /// **Not certain to, and said so.** A shutdown reaches the local engine;
    /// if the player has been switched to an MPD guest, the loop runs while the
    /// guest is live `[SPEC-BK-030]`, and this reports `false` rather than
    /// hanging on it.
    pub fn shutdown(mut self) -> bool {
        self._stop_avrcp.0.store(true, std::sync::atomic::Ordering::Relaxed);
        crate::frame::shutdown();
        self.command(Command::Shutdown);
        let stopped = wait_for_engine(&self.ended, Duration::from_secs(5));
        if let Some(rt) = self.runtime.take() {
            rt.shutdown_timeout(Duration::from_secs(1));
        }
        stopped
    }
}

/// Wait, at most `limit`, for the engine thread to say it has gone.
fn wait_for_engine(ended: &Receiver<Ended>, limit: Duration) -> bool {
    let until = std::time::Instant::now() + limit;
    loop {
        let left = until.saturating_duration_since(std::time::Instant::now());
        match ended.recv_timeout(left) {
            Ok(Ended::Engine) | Err(RecvTimeoutError::Disconnected) => return true,
            Ok(Ended::Web | Ended::Refused) => continue,
            Err(RecvTimeoutError::Timeout) => return false,
        }
    }
}

/// The listening -- plays, preferences, programmes -- is the one thing in
/// that file nothing can rebuild `[REQ-LIB-160]`. One snapshot now, so a
/// library that has never been backed up stops being so within a second of
/// starting, then hourly for as long as it runs. Ends when the player does.
fn spawn_backup(db: PathBuf, stopped: Receiver<()>) {
    let _ = std::thread::Builder::new().name("lempi-backup".into()).spawn(move || loop {
        match crate::backup::snapshot(&db) {
            Ok(p) => tracing::info!("listener state backed up to {}", p.display()),
            // Never fatal: a player that stops playing because it could not
            // write a backup has turned a precaution into the fault.
            Err(e) => tracing::warn!("listener backup failed ({e}); playback continues"),
        }
        match stopped.recv_timeout(Duration::from_secs(3600)) {
            Err(RecvTimeoutError::Timeout) => continue,
            _ => return,
        }
    });
}

/// Album names and the browse index come from the files' own tags, and
/// reading them takes ~18 s for five thousand files. Done in the background,
/// incrementally -- a no-op on every start after the first -- and off the
/// audio path entirely. `file_tags` is a catalogue table `[PI-DB-010]`, so
/// this reads `library`, not the listener database.
fn spawn_tag_scan(library: PathBuf) {
    let _ = std::thread::Builder::new().name("lempi-tagscan".into()).spawn(move || {
        if let Err(e) = crate::tags::backfill(&library, true) {
            tracing::warn!("tag scan unavailable ({e}); album names will be missing");
        }
    });
}

/// What the engine thread is started with.
struct EngineSetup {
    db: PathBuf,
    library: PathBuf,
    depth: usize,
    device: Option<String>,
    mpd_addr: Option<String>,
    mpd_root: Option<String>,
    writes_beside_audio: bool,
    paused: bool,
    power_off_allowed: bool,
    /// Where the path supervisor asks for a restart `[GDE-HST-230]`.
    ended: Sender<Ended>,
}

/// The published state, so the loop can read the listener's settings after the
/// engine has become an anonymous backend.
fn state_of(h: &EngineHandle) -> Arc<Mutex<PlayerState>> {
    h.state.clone()
}

fn engine_thread(setup: EngineSetup, tx: SyncSender<Started>) {
    let EngineSetup { db, library, depth, device, mpd_addr, mpd_root, writes_beside_audio, paused, power_off_allowed,
                      ended } = setup;
    let mut session = match Session::open(&db, &library, depth) {
        Ok(s) => s,
        Err(e) => {
            let _ = tx.send(Err(e.to_string()));
            return;
        }
    };
    tracing::info!("library: {} radio passages", session.lib.count_radio().unwrap_or(0));

    // A missing device must not stop the process: the UI still needs to come
    // up and say so, which is more use than exiting silently.
    // The supervisor opens the device on its own thread and owns it from
    // there `[SPEC-APS-060]`; this reports only what happened.
    let restart: crate::path::Restart = Box::new(move || {
        let _ = ended.send(Ended::Refused);
    });
    let (path, why) = crate::path::start_restartable(device, BUFFER_FRAMES * 2, Some(restart));
    tracing::info!("{why}");

    let (mut engine, handle) = Engine::new(path, session.depth());
    engine.set_power_off_allowed(power_off_allowed);
    // Taken before the handle is sent away: the loop below reads the listener's
    // settings from here once the engine has become an anonymous backend.
    let published = state_of(&handle);
    // `prime` is where the resumed passage is looked up and the queue is first
    // filled, so it is the last thing between a started process and a sounding
    // one `[PI3-FOUND-210]`. Timed separately from `Session::open` because the
    // two have entirely different remedies: one is a database open, the other
    // is selection.
    let primed = std::time::Instant::now();
    session.prime(&mut engine);
    tracing::info!("session prime: {}ms", primed.elapsed().as_millis());
    // Kept back before the handle goes: what a Pause slot asks is sent from
    // this loop `[SPEC-PAU-020]`.
    let pause_handle = handle.twin();
    if tx.send(Ok((handle, session.explanations(), session.controls()))).is_err() {
        return; // nobody left to control it
    }

    // Resume the play STATE, not just the position `[PI5-PWR-030]`.
    //
    // `player_state` has always recorded whether it was playing, and the
    // session read that column and threw it away -- so an appliance that lost
    // power, or was shut down deliberately from the settings page, came back
    // holding its place and silent. Restoring the position but not the
    // intention is half a resume.
    //
    // Safe against a missing speaker without waiting for one. Playing marks
    // the supervisor's interest, it checks for a dummy sink immediately rather
    // than up to WATCH later, and a dummy is treated as a failure -- which
    // makes `path.audible()` false, and the engine advances nothing while
    // nobody can hear it. So this resumes into silence only for as long as it
    // takes to notice, and the position is not spent.
    if paused {
        // `--paused` `[SPEC-STAR-101]`: said, not silent -- a node that was
        // playing and is not now is exactly what a listener would ask about.
        tracing::info!("starting paused, as asked{}", if session.resume_playing() {
            " (it was playing when it last stopped)"
        } else {
            ""
        });
    } else if session.resume_playing() {
        tracing::info!("resuming playback: it was playing when it last stopped");
        engine.play_on_resume();
    }

    // From here the engine is a **backend** rather than the engine
    // `[SPEC-BK-020]`. Everything above is setup, which is the process's
    // business and not a backend's -- priming, the store, the resume.
    //
    // The suppression windows are read from the published state rather than
    // from the engine, because the engine is about to stop being reachable by
    // name. They are the listener's settings and the same whoever plays.
    // `open_split`, not `open`. `PlayerStore::open(p)` is `open_split(p, p)`,
    // which makes the listener half look like the whole database: the alias
    // is then `main`, `ensure_library_tables_if_owned` decides this
    // connection owns the catalogue, and it creates empty `file_tags` and
    // `cover_art` in the LISTENER half -- shadows that mask the real ones
    // `[IMPL-DBSPLIT-025]`. Reproduced here 2026-09-11: dropped both, started
    // the player, and both came back. This is where lempi02w's own pair came
    // from `[PI-OWE-040]`, on every start, not from some older build.
    let saved_cue = crate::db::PlayerStore::open_split(&db, &library)
        .ok()
        .and_then(|s| s.load_settings())
        .map(|s| s.cue_sheets)
        .unwrap_or(false);
    // Read regardless of the feature so the configuration is the same either
    // way; only the guest that consumes it is gated.
    #[cfg(not(feature = "mpd"))]
    let _ = (&mpd_addr, &mpd_root, &saved_cue);
    let controls_for_switch = session.controls();
    if let Ok(mut c) = controls_for_switch.lock() {
        c.backend = Some("lempi".into());
    }
    let mut backend = crate::switch::Switching::new(Box::new(engine));

    #[cfg(feature = "mpd")]
    if let Some(addr) = mpd_addr {
        let root = mpd_root.unwrap_or_default();
        match crate::mpd_backend::MpdBackend::connect(
            &addr,
            &root,
            session.depth(),
            crate::SAMPLE_INTERVAL_MS,
        ) {
            Ok(mut guest) => {
                // `&library`, not `&db`. Both `nameable_uris` and `cue_uris`
                // read `passages`, `files` and `passage_recordings`, which are
                // library tables; `db` is the *listener* database
                // `[IMPL-DBSPLIT-025]`. On a node that gives no `--library`
                // the two are the same path, so this worked by accident
                // everywhere it had been tried -- and failed on `lempi02w`, the
                // one node that splits them, with `cannot name URIs for MPD (no
                // such table: passages)` on every start. Found 2026-09-22 by
                // turning `--features mpd` on there for the first time; the flag
                // had been passed to a binary that ignored it since the node
                // was built.
                if let Ok(c) = rusqlite::Connection::open(&library) {
                    match crate::mpd_backend::nameable_uris(&c, &root) {
                        Ok(n) => guest.attach_names(n),
                        Err(e) => tracing::error!("cannot name URIs for MPD ({e})"),
                    }
                    // Cue tracks, only when the listener has asked for them
                    // `[REQ-VIS-205]`. Read at startup: sheets written now are
                    // used from the next run, which the settings page says.
                    if saved_cue {
                        match crate::mpd_backend::cue_uris(&c, &root) {
                            Ok(m) => {
                                tracing::info!("{} passage(s) have a cue track to be named by", m.len());
                                guest.attach_cues(m);
                            }
                            Err(e) => tracing::error!("cannot map cue tracks ({e})"),
                        }
                    }
                }
                // `open_split` for the same reason as `saved_cue` above.
                if let Ok(st) = crate::db::PlayerStore::open_split(&db, &library) {
                    guest.attach_store(st);
                }
                backend.attach_guest(Box::new(guest));
                tracing::info!("MPD guest attached at {addr}; Lempi is still the one playing");
                if let Ok(mut c) = controls_for_switch.lock() {
                    c.guest_available = true;
                    c.guest_name = Some(format!("MPD at {addr}"));
                    // Something true before the first switch, so the control is
                    // evidently working rather than evidently blank.
                    c.switch_status = Some("Lempi is playing; the guest is attached and idle".into());
                }
            }
            Err(e) => tracing::warn!("MPD guest unavailable ({e}); continuing on the local engine"),
        }
    }

    // Otherwise paused until told otherwise. The producers fill regardless, so
    // pressing Play in the browser starts on a primed pipeline rather than an
    // underrun [REQ-AUD-142].
    // The tick may never wait on a write `[GDE-FBD-090]`: from here on this
    // thread's lines are queued, not written `[GDE-HST-140]`.
    crate::logging::this_thread_must_not_block();
    let mut rewinder = crate::rewind::Rewinder::new();
    // What a Pause slot will put back, carried over a restart `[SPEC-PAU-080]`.
    let mut pauser = crate::pause_slots::PauseSlots::new(session.load_pause_held());
    while !crate::playback::Playback::is_shutdown(&backend) {
        let submitted = crate::playback::Playback::tick(&mut backend);
        // Continuous radio: the queue never runs dry, so playback never ends.
        // The backend plays; the settings belong to the process `[SPEC-BK-020]`.
        let (suppress, queue_settings) = published
            .lock()
            .map(|s| {
                (
                    (s.skip_suppress_h, s.dequeue_suppress_h),
                    (s.queue_depth, s.sample_interval_ms),
                )
            })
            .unwrap_or((
                (crate::SKIP_SUPPRESS_H, crate::DEQUEUE_SUPPRESS_H),
                (crate::QUEUE_DEPTH, crate::SAMPLE_INTERVAL_MS),
            ));
        // Reaches whichever backend is live, and the one that is not
        // `[SPEC-MPD-105]`: the local engine already sees a change through its
        // own `Command` channel regardless, but a guest has no such channel,
        // so this is the only path that ever reaches it.
        crate::playback::Playback::apply_queue_settings(
            &mut backend,
            queue_settings.0,
            queue_settings.1,
        );
        // The four folder-writing settings, run here rather than in a request
        // handler: each walks the library and writes into a folder Lempi does
        // not own `[REQ-VIS-205]`, which is not work to do while a browser
        // waits.
        //
        // **These four and the `writes_files!` arms in `web.rs` are one list in
        // two places.** A setting with a route and no entry here is a checkbox
        // that persists and does nothing; one with an entry and no route cannot
        // be asked for. Change either and change both.
        run_generation(&library, &controls_for_switch, "cue sheets", "sheets",
            |c| c.cue_requested.take(), |c, s| c.cue_status = Some(s),
            |conn| crate::cue::generate(conn, false).map(|r| (r, "cue sheet", None)));
        run_generation(&library, &controls_for_switch, "cover art", "covers",
            |c| c.covers_requested.take(), |c, s| c.covers_status = Some(s),
            |conn| crate::covers::generate(conn, false).map(|r| (r, "cover", None)));
        // The route already refuses where the host forbids it; this is the
        // second lock on the same door `[REQ-AND-200]`, so no other path to
        // the request can write beside a phone's shared music.
        run_generation(&library, &controls_for_switch, "lyrics sidecar", "files",
            |c| c.sidecar_requested.take().filter(|_| writes_beside_audio),
            |c, s| c.sidecar_status = Some(s),
            |conn| {
                let note = saved_words_in_reach(conn, &db, &library);
                crate::lyrics_sidecar::generate(conn, false).map(|r| (r, "file", note))
            });
        // The odd one out: it writes into a client's cache rather than the
        // music folder, so it has somewhere to fail to find.
        run_generation(&library, &controls_for_switch, "lyrics cache", "files",
            |c| c.lyrics_requested.take(), |c, s| c.lyrics_status = Some(s),
            |conn| match crate::lyrics_cache::cache_dir() {
                // Not a failure: a machine the client has never run on has
                // nothing useful to write there `[SPEC-LYR-075]`.
                None => Err("no client cache on this machine; nothing written".to_string()),
                Some(dir) => {
                    let note = saved_words_in_reach(conn, &db, &library);
                    crate::lyrics_cache::generate(conn, &dir, false).map(|r| (r, "song", note))
                }
            });
        // A switch asked for by the browser happens here, where the backends
        // are `[SPEC-BK-030]`. Taken before the refill so the incoming side is
        // topped up rather than the outgoing one.
        let asked = controls_for_switch.lock().ok().and_then(|mut c| c.switch_requested.take());
        if let Some(which) = asked {
            let target = if which == "mpd" {
                crate::switch::Side::Guest
            } else {
                crate::switch::Side::Local
            };
            // Seamless: the passage that is playing crosses at the position it
            // has reached, and the outgoing side is not silenced until the
            // incoming one is audible `[SPEC-BK-065]`.
            let said = match session.hand_over_seamless(&mut backend, target, 600, HANDOFF_LEAD_MS)
            {
                Ok(h) => {
                    let how = match h.stopped {
                        Some(crate::switch::Stopped::Faded) => "faded",
                        Some(crate::switch::Stopped::Cut) => "cut",
                        None => "already there",
                    };
                    let lost = if h.carried.lost.is_empty() {
                        String::new()
                    } else {
                        format!(", {} could not be carried", h.carried.lost.len())
                    };
                    // Said rather than assumed: a handoff that found nothing
                    // playing, or one the other side never answered, is a
                    // different event from a seamless one `[PI3-API-030]`.
                    let seam = match (h.resumed, h.took_ms) {
                        (Some((_, at)), Some(ms)) => {
                            format!(", resumed {:.1}s in after {ms} ms", at as f64 / 1000.0)
                        }
                        (Some((_, at)), None) => format!(
                            ", resumed {:.1}s in but the other side never sounded",
                            at as f64 / 1000.0
                        ),
                        (None, _) => ", nothing was playing to carry".to_string(),
                    };
                    format!(
                        "now on {which} ({how}, {} passage(s) carried{lost}{seam})",
                        h.carried.moved.len()
                    )
                }
                Err(e) => format!("refused: {e}"),
            };
            tracing::info!("switch: {said}");
            if let Ok(mut c) = controls_for_switch.lock() {
                c.switch_status = Some(said);
                c.backend = Some(which);
            }
        }

        // A seek asked for by the browser, applied to the side that is
        // sounding `[REQ-VIS-225]`. Taken here for the same reason a switch is:
        // the backends live on this thread and nowhere else.
        let seek_ask = controls_for_switch.lock().ok().and_then(|mut c| c.seek_requested.take());
        if let Some((passage, ms)) = seek_ask {
            crate::playback::Playback::seek_to(&mut backend, passage, ms);
        }

        // What the side now sounding can do, published where the browser can
        // read it `[SPEC-BK-040]`. Taken every pass rather than at a switch,
        // so it is right even for the side the player started on.
        {
            let caps = crate::playback::Playback::capabilities(&backend);
            if let Ok(mut c) = controls_for_switch.lock() {
                c.can_seek = caps.seek;
                c.can_eq = caps.eq;
                c.can_tempo_pitch = caps.tempo_pitch;
                c.can_ab_loop = caps.ab_loop;
            }
        }
        session.refill(&mut backend, suppress);
        pause_slots_pass(&session, &published, &controls_for_switch, pause_handle.as_ref(), &mut pauser);
        // Rew `[SPEC-REW-010]`, here because the backend is, and after the
        // refill because that is where the departures that return its
        // pointer to the top are drained `[SPEC-REW-030]`.
        {
            let asked = controls_for_switch
                .lock()
                .map(|mut c| std::mem::take(&mut c.rewind_requested))
                .unwrap_or(false);
            let (on_air, following) = published
                .lock()
                .map(|s| (s.current.as_ref().map(|e| e.passage_id), !s.echo_node.follow_host.is_empty()))
                .unwrap_or((None, false));
            let view = rewinder.pass(&session.lib, &mut backend, session.departures(), on_air, asked, following);
            if let Ok(mut c) = controls_for_switch.lock() {
                c.rewind = view;
            }
        }
        // Nothing submitted means the ring is comfortably full -- the engine
        // declines to mix less than a threshold's worth -- so there is time to
        // spare. Sleeping through it is the difference between a loop that
        // wakes hundreds of times a second to move a handful of samples and one
        // that wakes when there is work. The ring holds ~14 s, so this pause is
        // three orders of magnitude inside the margin.
        if submitted == 0 {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    // The tick is over, so this thread may wait: let what it queued be
    // written before the program goes on to exit `[GDE-HST-140]`.
    crate::logging::flush(Duration::from_millis(500));
}

/// One pass of the Pause slots `[SPEC-PAU-020]`: ask what is in force --
/// this node's own programme, or its leader's Pause slot while it follows
/// `[SPEC-PAU-090]` -- and send what that asks.
///
/// **Nothing is done while what is in force is unknown**: before the first
/// Director is built, or while following a node that has not said. Unknown
/// is not music, and taking it for music would play a player a Pause slot
/// had paused, at every start.
fn pause_slots_pass(
    session: &Session,
    published: &Arc<Mutex<crate::engine::PlayerState>>,
    controls: &crate::session::SharedControls,
    handle: Option<&EngineHandle>,
    pauser: &mut crate::pause_slots::PauseSlots,
) {
    use crate::pause_slots::{Act, Seen};
    let Ok((playing, presses, following, leader)) = published.lock().map(|s| {
        (s.playing, s.presses, !s.echo_node.follow_host.trim().is_empty(), s.echo_node.leader_pause)
    }) else {
        return;
    };
    // A follower's own Pause slots do nothing while it follows `[SPEC-PAU-090]`.
    let slot = if following { leader.map(|l| l.slot) } else { session.pause_slot_now() };
    let Some(slot) = slot else { return };
    if let Ok(mut c) = controls.lock() {
        c.pause_slot = slot;
    }
    let leader_playing = if following { leader.map(|l| l.playing) } else { None };
    let was = pauser.held();
    let step = pauser.pass(Seen { slot, playing, presses, leader_playing });
    if let Some(act) = step.act {
        let named = |id: i64| session.slot_name(id).unwrap_or_else(|| format!("slot {id}"));
        let why = match (slot, following) {
            (Some(id), false) => format!("{} on air", named(id)),
            (Some(_), true) => "the followed node's Pause slot".to_string(),
            (None, false) => "a music slot on air, putting back what the Pause slot found".to_string(),
            (None, true) => "the followed node's Pause slot over, putting back what it found".to_string(),
        };
        match handle {
            Some(h) => {
                h.send(match act {
                    Act::Pause => Command::AutoPause,
                    Act::Play => Command::AutoPlay,
                });
                tracing::info!("pause slots: {} -- {why}", if act == Act::Pause { "paused" } else { "playing" });
            }
            // Said, not silent: a Pause slot that cannot reach the engine
            // is a player that will not pause `[CLAUDE.md §5]`.
            None => tracing::error!("pause slots: would have {act:?} ({why}), but no handle reaches the engine"),
        }
    }
    if step.changed {
        session.keep_pause_held(pauser.held());
        if let (Some(h), Some(old)) = (pauser.held(), was) {
            if h.play != old.play && h.slot == old.slot {
                tracing::info!(
                    "pause slots: {} pressed; the end of the Pause slots will {}",
                    if h.play { "Play" } else { "Pause" },
                    if h.play { "keep playing" } else { "leave it paused" }
                );
            }
        }
    }
}

/// Run one folder-writing setting when the browser has asked for it.
///
/// The four of them `[REQ-VIS-205]`, `[REQ-VIS-210]`, `[REQ-VIS-215]`,
/// `[REQ-VIS-220]` differ only in which intent cell they read, which module
/// they call and what they call the files. Written four times they drifted --
/// one of them was pasted with the wrong status field and reported into another
/// setting's line -- so they are written once.
///
/// **Turning one off leaves what was written.** Deleting files from someone's
/// music folder is a larger act than declining to add more, and is not what
/// unticking a box asked for; `off_noun` names what stays.
///
/// **`library`, not the listener database.** Every one of the four reads
/// catalogue tables and nothing else -- `files`, `passages`,
/// `passage_recordings`, `recordings`, `artists`, `recording_artists`,
/// `file_tags`, `cover_art`, `release_recordings`, `lyrics` -- all of them
/// on the catalogue side of a split `[IMPL-DBSPLIT-025]`. This opened the
/// path the player was *started* with, which on a split installation is the
/// listener half, so every one of them failed on the first statement with
/// "no such table: passages". Found on `lempi02w` 2026-09-11, where `covers`
/// and `cue_sheets` were both switched on and had been failing since that
/// appliance split; it would have started failing here the moment the local
/// database split too.
///
/// Unsplit, the two paths are the same file and nothing about this changes.
fn run_generation(
    db: &Path,
    controls: &SharedControls,
    label: &str,
    off_noun: &str,
    take: impl Fn(&mut Controls) -> Option<bool>,
    status: impl Fn(&mut Controls, String),
    run: impl Fn(&rusqlite::Connection) -> Result<(crate::report::Written, &'static str, Option<String>), String>,
) {
    let Some(asked) = controls.lock().ok().and_then(|mut c| take(&mut c)) else { return };
    let said = if !asked {
        format!("off; {off_noun} already written are left alone")
    } else {
        match rusqlite::Connection::open(db).map_err(|e| e.to_string()).and_then(|c| run(&c)) {
            Ok((rep, noun, note)) => {
                for f in &rep.failed {
                    tracing::warn!("{label}: {f}");
                }
                // What the run could not do, in the sentence the person who
                // asked for it reads, not only in a log `[GDE-DEP-060]`.
                match note {
                    Some(note) => format!("{}; {note}", rep.summary(noun)),
                    None => rep.summary(noun),
                }
            }
            Err(e) => e,
        }
    };
    tracing::info!("{label}: {said}");
    if let Ok(mut c) = controls.lock() {
        status(&mut c, said);
    }
}

/// Put the words saved for passages in reach of a file writer's catalogue
/// connection, so they are chosen before the imported ones `[SPEC-LYR-176]`.
/// `None`, or what the run's own sentence must say: where they cannot be read
/// the writer goes on with the imported words, as `[SPEC-LYR-176]` decides,
/// and both the log and the setting's line say so rather than the files
/// quietly lacking what a person typed `[GDE-DEP-060]`.
///
/// **Copied, and the listener let go -- not left attached.** Until 2026-11-13
/// the listener stayed attached for the run. A writer reads saved words while
/// its walk over every radio passage is still being stepped, and SQLite ends a
/// connection's read of a file only when no statement of that connection is
/// active: so the first passage with saved words took a read lock on the
/// listener that was held to the end of the walk -- some 12,000 passages, and
/// for the sidecar a file written at each. In WAL mode that costs nothing. On
/// a rollback-journal listener it refuses every commit the player makes in
/// that time, each after the five-second wait: the resume row, plays,
/// preferences, the words being saved. That is the hub's outage of 2026-11-12
/// `[SPEC-STAR-106]`, on a node, from a checkbox. Reproduced in a rollback-
/// journal file before the change, and held by the test below since.
///
/// Now the table is read once into a temporary one of the writer's own and
/// the listener is detached before the walk starts, so the lock lasts one
/// statement whatever the mode. An unqualified `passage_lyrics`, which is how
/// `lyrics.rs` names it, finds the temporary table first. Every node holds
/// every row `[SPEC-LYR-200]`; MuLibPlay's 2,288 texts would be about 3 MB.
fn saved_words_in_reach(conn: &rusqlite::Connection, listener: &Path, library: &Path) -> Option<String> {
    if listener == library {
        return None; // one file holds both halves: a test fixture's
    }
    let copied = conn
        .execute("ATTACH DATABASE ?1 AS lis", [crate::db::read_only_uri(listener)])
        .and_then(|_| {
            let made = conn.execute_batch(
                "CREATE TEMP TABLE passage_lyrics AS SELECT * FROM lis.passage_lyrics;
                 CREATE INDEX temp.passage_lyrics_key ON passage_lyrics(audio_md5, kind, start_ms);",
            );
            // Let go whether or not the copy was made.
            if let Err(e) = conn.execute_batch("DETACH DATABASE lis") {
                tracing::warn!("lyric files: {} could not be let go of ({e})", listener.display());
            }
            made
        });
    copied.err().map(|e| {
        tracing::warn!(
            "lyric files: the words saved in {} could not be read ({e}); written from the imported words only",
            listener.display()
        );
        format!("the saved words could not be read ({e}), so these are from the imported words only")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `[SPEC-LYR-176]` as the player runs it, which no test did before
    /// 2026-11-13: the two writers' own tests keep `passage_lyrics` in the one
    /// in-memory file with the catalogue. Here the pair is split and on disk,
    /// the catalogue opened as `run_generation` opens it, and the listener a
    /// rollback-journal file -- the mode in which a lock left on it is an
    /// outage `[SPEC-STAR-106]`.
    ///
    /// The saved words are chosen, a marked passage gets no file, **and a
    /// commit to the listener lands while the writer's walk is still being
    /// stepped and has already read saved words.**
    #[test]
    fn the_lyric_writers_read_saved_words_and_let_go_of_the_listener() {
        let dir = std::env::temp_dir().join(format!("lempi-host-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (listener, library) = (dir.join("listener.db"), dir.join("library.db"));
        let lib = rusqlite::Connection::open(&library).unwrap();
        lib.execute_batch(
            "CREATE TABLE files (file_id INTEGER PRIMARY KEY, path TEXT, audio_md5 TEXT);
             CREATE TABLE passages (passage_id INTEGER PRIMARY KEY, file_id INTEGER, kind TEXT,
                                    start_ms INTEGER, end_ms INTEGER,
                                    passage_uid TEXT GENERATED ALWAYS AS (printf('%032x', passage_id)) VIRTUAL);
             CREATE TABLE passage_recordings (passage_id INTEGER, mbid TEXT, weight REAL DEFAULT 1.0);
             CREATE TABLE lyrics (mbid TEXT PRIMARY KEY, text TEXT, source TEXT, fetched_at TEXT);",
        )
        .unwrap();
        for id in 1..=3 {
            lib.execute(
                "INSERT INTO files VALUES (?1, ?2, ?3)",
                rusqlite::params![id, dir.join(format!("song{id}.mp3")).to_string_lossy(), format!("md5-{id}")],
            )
            .unwrap();
            lib.execute("INSERT INTO passages VALUES (?1, ?1, 'radio', 0, 100000)", [id]).unwrap();
            lib.execute(
                "INSERT INTO passage_recordings (passage_id, mbid) VALUES (?1, ?2)",
                rusqlite::params![id, format!("mb{id}")],
            )
            .unwrap();
            lib.execute(
                "INSERT INTO lyrics VALUES (?1, ?2, 'mulibplay', '2026-01-01')",
                rusqlite::params![format!("mb{id}"), format!("imported {id}")],
            )
            .unwrap();
        }
        drop(lib);
        let lis = rusqlite::Connection::open(&listener).unwrap();
        lis.execute_batch(
            "PRAGMA journal_mode = DELETE;
             CREATE TABLE passage_lyrics (audio_md5 TEXT NOT NULL, kind TEXT NOT NULL, start_ms INTEGER NOT NULL,
                 end_ms INTEGER NOT NULL, mbid TEXT, text TEXT NOT NULL, no_words INTEGER NOT NULL DEFAULT 0,
                 updated_at TEXT NOT NULL, origin TEXT,
                 passage_uid TEXT GENERATED ALWAYS AS (NULL) VIRTUAL, PRIMARY KEY (audio_md5, kind, start_ms));
             CREATE TABLE player_state (id INTEGER PRIMARY KEY, position_ms INTEGER);
             INSERT INTO player_state VALUES (1, 0);
             INSERT INTO passage_lyrics VALUES
                 ('md5-1', 'radio', 0, 100000, 'mb1', 'typed for one', 0, '2026-11-12 10:00:00.000', 'here'),
                 ('md5-2', 'radio', 0, 100000, 'mb2', '', 1, '2026-11-12 10:00:00.000', 'here');",
        )
        .unwrap();
        drop(lis);

        // As `run_generation` opens it: the catalogue, plainly.
        let conn = rusqlite::Connection::open(&library).unwrap();
        assert_eq!(saved_words_in_reach(&conn, &listener, &library), None, "the saved words were read");

        // A walk in progress, as each writer's is, that has read saved words.
        let saved = crate::db::SavedLyrics::load(&conn, "main").unwrap();
        let mut walk = conn.prepare("SELECT passage_id FROM passages ORDER BY passage_id").unwrap();
        let mut rows = walk.query([]).unwrap();
        let first: i64 = rows.next().unwrap().unwrap().get(0).unwrap();
        assert_eq!(
            crate::db::shown_lyrics(&conn, "main", &saved, first).unwrap().as_deref(),
            Some("typed for one"),
            "the passage's own words, from the listener half"
        );
        // The player's resume row, a moment later, on the same listener.
        let player = rusqlite::Connection::open(&listener).unwrap();
        player.busy_timeout(Duration::from_millis(200)).unwrap();
        player
            .execute("UPDATE player_state SET position_ms = 1000", [])
            .expect("a commit to the listener is refused while a lyric writer walks: it kept its read lock");
        assert!(rows.next().unwrap().is_some(), "and the walk goes on");
        drop(rows);
        drop(walk);

        let rep = crate::lyrics_sidecar::generate(&conn, false).unwrap();
        assert_eq!(rep.written, 2, "{}", rep.summary("file"));
        assert_eq!(std::fs::read_to_string(dir.join("song1.lyrics")).unwrap(), "typed for one");
        assert!(!dir.join("song2.lyrics").exists(), "a passage marked as having no words gets no file");
        assert_eq!(std::fs::read_to_string(dir.join("song3.lyrics")).unwrap(), "imported 3");
        drop(conn);

        // A listener that cannot be read: said, in words for the setting's
        // line, and the run goes on with the imported words `[SPEC-LYR-176]`.
        let conn = rusqlite::Connection::open(&library).unwrap();
        let note = saved_words_in_reach(&conn, &dir.join("no-such-listener.db"), &library);
        assert!(note.as_deref().is_some_and(|n| n.contains("imported words only")), "{note:?}");
        std::fs::remove_file(dir.join("song1.lyrics")).unwrap();
        assert_eq!(crate::lyrics_sidecar::generate(&conn, false).unwrap().written, 2, "song1 and the marked song2");
        assert_eq!(std::fs::read_to_string(dir.join("song1.lyrics")).unwrap(), "imported 1");
        drop(conn);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A session that cannot open is returned to the caller, not printed and
    /// lost inside a thread -- and its text is the session's own, so `lempi`
    /// writes exactly the two lines it wrote before this was a library.
    #[test]
    fn a_session_that_cannot_open_is_an_error_the_caller_receives() {
        let dir = std::env::temp_dir().join(format!("lempi-host-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let missing = dir.join("no-such.db");
        let cfg = Config {
            listener: missing.clone(),
            library: missing,
            depth: 3,
            device: None,
            echo_offset_frames: 0,
            echo_fleet_min_frames: 0,
            echo_rate: 44_100,
            follow: None,
            mpd_addr: None,
            mpd_root: None,
            web_port: None,
            also_port_80: false,
            web_loopback_only: false,
            web_secret: None,
            writes_beside_audio: false,
            edits_lyrics: false,
            backup: false,
            tag_scan: false,
            integrity_check: false,
            paused: false,
        };
        match Player::start(cfg) {
            Err(StartError::Engine(e)) => assert!(!e.is_empty()),
            Err(other) => panic!("expected the session's own error, got {other}"),
            Ok(_) => panic!("a missing database must not start"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn start_errors_say_what_lempi_said_before() {
        assert_eq!(StartError::EngineGone.to_string(), "engine failed to start");
        let addr = SocketAddr::from(([0, 0, 0, 0], 5720));
        let e = StartError::Listen {
            addr,
            error: std::io::Error::new(std::io::ErrorKind::AddrInUse, "in use"),
        };
        assert_eq!(e.to_string(), "cannot listen on 0.0.0.0:5720: in use");
    }
}
