//! The real Director, run for a year over a copy of a pair, with every play
//! kept for reports afterwards `[GDE-SIM-010]`.
//!
//! `seasonsim`'s loop, kept whole rather than summarised: from midnight of
//! `--from` for `--days`, one pick at a time --
//!
//! - each pick is chosen at the moment it starts, by `decide`, or by
//!   `decide_relaxed` when nothing is eligible, as the session does;
//! - it is marked and settled as a play at that moment, as a passage that
//!   plays through is, and the clock moves on by its length;
//! - the last `queue_depth` picks are kept out of the next.
//!
//! Nothing is skipped and nobody queues anything by hand. Nothing is written
//! to the pair: it is opened once, read-only, through `Library`, and the
//! Director holds every play of the run in memory. Give it copies made by
//! SQLite's backup all the same, never a node's live pair or a file copy
//! `[CLAUDE.md §12]`.
//!
//! What it writes is the results database `--out`: one row in `runs` per run,
//! the catalogue as the run saw it in `passages`, and every pick in `plays`.
//! Runs accumulate, so runs with other defaults land beside the first and
//! `tools/simreport.py` compares them.
//!
//! The six `--rec-*`/`--art-*` values replace the defaults a subject the
//! listener never tuned is weighed on, and nothing else: a value the listener
//! set stays as set, and a value left unset beside it takes the new default.
//!
//! `--nearest K` goes one step further for recordings `[GDE-SIM-050]`: once,
//! before the first pick, each recording missing any value takes the mean of
//! that value over the K recordings nearest it by flavor that have all three
//! set. Those derived values are kept in `derived_tunings`, beside their
//! neighbours, and never in a column that says "hand rated".

use std::path::{Path, PathBuf};
use std::time::Instant;

use rusqlite::{params, Connection};

use lempi_player::cli::specs::playsim as opt;
use lempi_player::db::Library;
use lempi_player::director::flavor::Similarity;
use lempi_player::director::frequency::{DefaultTunings, Tuning};
use lempi_player::director::library::{Director, Lottery, NearestRule, NearestTunings, Rng};
use lempi_player::director::occasion::civil_from_unix;
use lempi_player::director::programme::PauseEnd;

/// Days since 1970-01-01 of a civil date: the inverse of `civil_from_unix`.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn parse_date(s: &str) -> Option<(i64, i64, i64)> {
    let mut it = s.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

/// One pick of the run.
struct Play {
    at: i64,
    passage_id: i64,
    relaxed: bool,
    place: String,
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS runs (
    run_id          INTEGER PRIMARY KEY,
    label           TEXT,
    created_at      TEXT NOT NULL,
    build           TEXT NOT NULL,
    listener        TEXT NOT NULL,
    library         TEXT NOT NULL,
    sim_from        INTEGER NOT NULL,   -- unix seconds, local midnight of --from
    sim_until       INTEGER NOT NULL,   -- unix seconds the run was to end
    utc_offset_min  INTEGER NOT NULL,
    days            INTEGER NOT NULL,
    seed            INTEGER NOT NULL,
    reserve         INTEGER NOT NULL,
    queue_depth     INTEGER NOT NULL,
    profanity       REAL NOT NULL,
    artist_scale    REAL NOT NULL,
    recording_scale REAL NOT NULL,
    rec_rotation    REAL NOT NULL,      -- the defaults this run weighed untuned values on
    rec_recovery    REAL NOT NULL,
    rec_restraint   REAL NOT NULL,
    art_rotation    REAL NOT NULL,
    art_recovery    REAL NOT NULL,
    art_restraint   REAL NOT NULL,
    changed         TEXT NOT NULL,      -- which defaults differ from the player's, or ''
    radio_passages  INTEGER NOT NULL,
    picks           INTEGER NOT NULL,
    relaxed         INTEGER NOT NULL,
    stopped_at      INTEGER,            -- set when a run found nothing to choose
    elapsed_s       REAL NOT NULL
);
CREATE TABLE IF NOT EXISTS passages (
    run_id        INTEGER NOT NULL,
    passage_id    INTEGER NOT NULL,
    uid           TEXT,
    mbid          TEXT,
    title         TEXT,
    artist        TEXT,
    artist_mbid   TEXT,
    album         TEXT,
    duration_ms   INTEGER NOT NULL,
    held          INTEGER NOT NULL,     -- passages.director_hold: never chosen
    christmas     INTEGER NOT NULL,
    hand_rated    INTEGER NOT NULL,     -- its recording has a value the listener set
    artist_rated  INTEGER NOT NULL,     -- an artist it credits has one
    rotation      REAL NOT NULL,        -- the recording's tuning as this run weighed it
    recovery      REAL NOT NULL,
    restraint     REAL NOT NULL,
    PRIMARY KEY (run_id, passage_id)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS plays (
    run_id      INTEGER NOT NULL,
    seq         INTEGER NOT NULL,
    at          INTEGER NOT NULL,       -- unix seconds the pick started
    passage_id  INTEGER NOT NULL,
    relaxed     INTEGER NOT NULL,       -- chosen by the fallback, rotation set aside
    place       TEXT NOT NULL,          -- flow, moved_up, filler, backfill [SPEC-XMR-040]
    PRIMARY KEY (run_id, seq)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS plays_by_passage ON plays (run_id, passage_id);
-- --nearest: each recording's values taken from its neighbours, and those
-- neighbours. Derived, not set: `passages.hand_rated` never counts these.
CREATE TABLE IF NOT EXISTS derived_tunings (
    run_id      INTEGER NOT NULL,
    mbid        TEXT NOT NULL,
    rotation    REAL NOT NULL,          -- the mean over its neighbours, log10 hours
    recovery    REAL NOT NULL,
    restraint   REAL NOT NULL,
    PRIMARY KEY (run_id, mbid)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS derived_neighbours (
    run_id      INTEGER NOT NULL,
    mbid        TEXT NOT NULL,
    rank        INTEGER NOT NULL,       -- 1 is nearest
    neighbour   TEXT NOT NULL,          -- a recording with all three values set
    distance    REAL NOT NULL,
    PRIMARY KEY (run_id, mbid, rank)
) WITHOUT ROWID;
-- Every passage of every run with its play count: what most reports start from.
CREATE VIEW IF NOT EXISTS play_counts AS
    SELECT p.*, COUNT(pl.seq) AS plays
    FROM passages p LEFT JOIN plays pl USING (run_id, passage_id)
    GROUP BY p.run_id, p.passage_id;
";

/// Refuse an `--out` that is one of the pair: the one way this tool could
/// write to a listener.
fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn real_or(args: &lempi_player::cli::Args, o: &lempi_player::cli::Opt, d: f64) -> f64 {
    match args.text(o) {
        None => d,
        Some(v) => v.parse::<f64>().ok().filter(|x| x.is_finite()).unwrap_or_else(|| {
            opt::SPEC.fail(&format!("{} must be a number, not {v:?}", o.name))
        }),
    }
}

fn main() {
    let args = opt::SPEC.parse();
    let db = PathBuf::from(args.need(&opt::LISTENER));
    let library = PathBuf::from(args.need(&opt::LIBRARY));
    let out = PathBuf::from(args.need(&opt::OUT));
    if same_file(&out, &db) || same_file(&out, &library) {
        opt::SPEC.fail("--out names the pair; the results go in a database of their own");
    }
    let days = args.must_size(&opt::DAYS).max(1) as i64;
    let seed = args.int(&opt::SEED).unwrap_or(1);
    let label = args.text(&opt::LABEL).unwrap_or("").to_string();
    let nearest = args.must_size(&opt::NEAREST);
    let weight_by = args.need(&opt::NEAREST_WEIGHT).to_string();
    let mean_by = args.need(&opt::NEAREST_MEAN).to_string();
    let rule = NearestRule {
        inverse_distance: match weight_by.as_str() {
            "equal" => false,
            "inverse" => true,
            _ => opt::SPEC.fail("--nearest-weight is equal or inverse"),
        },
        linear: match mean_by.as_str() {
            "log" => false,
            "linear" => true,
            _ => opt::SPEC.fail("--nearest-mean is log or linear"),
        },
        untuned_artist_rotation: real_or(&args, &opt::UNTUNED_ARTIST_COOLDOWN, 1.0),
    };
    if rule.untuned_artist_rotation <= 0.0 {
        opt::SPEC.fail("--untuned-artist-cooldown must be above zero");
    }
    let similarity = Similarity::parse(args.need(&opt::SIMILARITY))
        .unwrap_or_else(|| opt::SPEC.fail("--similarity is distance or direction"));
    let radial_weight = args.text(&opt::RADIAL_WEIGHT).map(|_| real_or(&args, &opt::RADIAL_WEIGHT, 0.0));
    if radial_weight.is_some() && similarity != Similarity::Direction {
        opt::SPEC.fail("--radial-weight is for --similarity direction");
    }
    if radial_weight.is_some_and(|k| k < 0.0) {
        opt::SPEC.fail("--radial-weight must not be negative");
    }
    let stages_arg = args.need(&opt::DIRECTION_STAGES).to_string();
    let (dir_shaping, dir_flow) = match stages_arg.as_str() {
        "both" => (true, true),
        "shaping" => (true, false),
        "flow" => (false, true),
        _ => opt::SPEC.fail("--direction-stages is both, shaping or flow"),
    };
    let direction_cap = args.text(&opt::DIRECTION_CAP).map(|_| real_or(&args, &opt::DIRECTION_CAP, 0.5));
    if direction_cap.is_some_and(|w| !(0.0..=1.0).contains(&w)) {
        opt::SPEC.fail("--direction-cap is between 0 and 1");
    }
    if similarity != Similarity::Direction && (direction_cap.is_some() || stages_arg != "flow") {
        opt::SPEC.fail("--direction-cap and --direction-stages are for --similarity direction");
    }
    let lottery = args.text(&opt::DIRECTION_LOTTERY).map(|s| {
        Lottery::parse(s).unwrap_or_else(|| {
            opt::SPEC.fail("--direction-lottery is rank:D with D in (0, 1], or score:H with H at least 1")
        })
    });
    if lottery.is_some() && similarity != Similarity::Direction {
        opt::SPEC.fail("--direction-lottery is for --similarity direction");
    }

    let base = DefaultTunings::default();
    let defaults = DefaultTunings {
        recording: Tuning {
            rotation: real_or(&args, &opt::REC_ROTATION, base.recording.rotation),
            recovery: real_or(&args, &opt::REC_RECOVERY, base.recording.recovery),
            restraint: real_or(&args, &opt::REC_RESTRAINT, base.recording.restraint),
        },
        artist: Tuning {
            rotation: real_or(&args, &opt::ART_ROTATION, base.artist.rotation),
            recovery: real_or(&args, &opt::ART_RECOVERY, base.artist.recovery),
            restraint: real_or(&args, &opt::ART_RESTRAINT, base.artist.restraint),
        },
    };
    let changed: Vec<String> = [
        ("rec_rotation", defaults.recording.rotation, base.recording.rotation),
        ("rec_recovery", defaults.recording.recovery, base.recording.recovery),
        ("rec_restraint", defaults.recording.restraint, base.recording.restraint),
        ("art_rotation", defaults.artist.rotation, base.artist.rotation),
        ("art_recovery", defaults.artist.recovery, base.artist.recovery),
        ("art_restraint", defaults.artist.restraint, base.artist.restraint),
    ]
    .iter()
    .filter(|(_, v, b)| v != b)
    .map(|(n, v, _)| format!("{n}={v}"))
    .chain((nearest > 0).then(|| format!("nearest={nearest}")))
    .chain((nearest > 0 && rule.inverse_distance).then(|| "weight=inverse".to_string()))
    .chain((nearest > 0 && rule.linear).then(|| "mean=linear".to_string()))
    .chain(
        (nearest > 0 && rule.untuned_artist_rotation != 1.0)
            .then(|| format!("untuned_artist_cooldown={}", rule.untuned_artist_rotation)),
    )
    .chain((similarity != Similarity::Distance).then(|| format!("similarity={}", similarity.as_str())))
    .chain(radial_weight.map(|k| format!("radial={k}")))
    .chain((stages_arg != "flow").then(|| format!("direction_stages={stages_arg}")))
    .chain(direction_cap.map(|w| format!("direction_cap={w}")))
    .chain(lottery.filter(|l| *l != Lottery::default()).map(|l| format!("direction_lottery={}", l.tag())))
    .collect();
    let changed = changed.join(" ");

    let lib = Library::open_split(&db, &library).unwrap_or_else(|e| {
        eprintln!("cannot open {} with {}: {e:?}", db.display(), library.display());
        std::process::exit(1);
    });
    // What the session would hand its Director, read through the same
    // read-only connection, as `seasonsim` does.
    let settings = lib.load_settings().unwrap_or_default();
    let tolerance = lib.load_profanity_tolerance();
    let manual = lib.load_manual_slot();
    let depth = settings.queue_depth.max(1);
    let reserve = match args.need(&opt::CHRISTMAS) {
        "on" => true,
        "off" => false,
        "player" => lib.load_christmas_reserve(),
        _ => opt::SPEC.fail("--christmas is on, off or player"),
    };

    let t0 = Instant::now();
    let mut dir: Director = lib.director().unwrap_or_else(|e| {
        eprintln!("director load failed: {e:?}");
        std::process::exit(1);
    });
    let loaded = t0.elapsed();
    dir.set_suppress_h((settings.skip_suppress_h, settings.dequeue_suppress_h));
    dir.set_profanity_tolerance(tolerance);
    dir.programme_mut().set_manual_slot(manual);
    dir.set_christmas_reserve(reserve);
    dir.set_default_tunings(defaults);
    dir.set_similarity(similarity);
    if let Some(k) = radial_weight {
        dir.set_direction_radial_weight(k);
    }
    if let Some(w) = direction_cap {
        dir.set_direction_weight_cap(w);
    }
    dir.set_direction_stages(dir_shaping, dir_flow);
    if let Some(l) = lottery {
        dir.set_direction_lottery(l);
    }
    let tn = Instant::now();
    let found = dir.nearest_tuned(nearest, rule);
    if nearest > 0 {
        dir.set_derived_tunings(found.derived.iter().map(|n| (n.mbid.clone(), n.tuning)).collect());
    }
    let derived_s = tn.elapsed().as_secs_f64();

    let offset = dir.programme().utc_offset_minutes * 60;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (y, m, d) = match args.text(&opt::FROM) {
        Some(s) => parse_date(s).unwrap_or_else(|| opt::SPEC.fail("--from must be YYYY-MM-DD")),
        None => {
            let (y, m, d) = civil_from_unix(dir.programme().local_secs(now));
            (y as i64, m as i64, d as i64)
        }
    };
    let start = days_from_civil(y, m, d) * 86_400 - offset;
    let end = start + days * 86_400;

    // Said before anything runs, so a wrong assumption is a line to read
    // rather than a year of plays to discover it in `[GDE-DEP-060]`.
    let policy = dir.policy();
    println!(
        "playsim {}: {} radio passages ({} held), offset {:+} min, queue depth {depth}, loaded in {:.1} s",
        lempi_player::GIT,
        dir.len(),
        dir.entries().filter(|e| dir.is_held(e.passage_id)).count(),
        offset / 60,
        loaded.as_secs_f64(),
    );
    println!(
        "from {y:04}-{m:02}-{d:02} for {days} days, seed {seed}, reserve {}, profanity {:.2}, \
         time scales artist {} recording {}",
        if reserve { "on" } else { "off" },
        tolerance.get(),
        policy.artist_scale.get(),
        policy.recording_scale.get(),
    );
    println!(
        "defaults: recording {:.4}/{:.4}/{:.4}, artist {:.4}/{:.4}/{:.4} (rotation/recovery/restraint){}",
        defaults.recording.rotation,
        defaults.recording.recovery,
        defaults.recording.restraint,
        defaults.artist.rotation,
        defaults.artist.recovery,
        defaults.artist.restraint,
        if changed.is_empty() { ", the player's own".to_string() } else { format!(", changed: {changed}") },
    );
    // Which measure shapes and orders, and with what constants: a direction
    // run on a library too small to measure them is a distance run, and must
    // say so here rather than in a year of identical plays `[SPEC-FDR-030]`.
    match (similarity, dir.direction_constants()) {
        (Similarity::Distance, _) => println!("similarity: distance, as the Director has always measured"),
        (Similarity::Direction, Some(dc)) => println!(
            "similarity: distance and direction; library medians over {} pairs: distance {:.4}, \
             angle {:.2} deg, radial {:.4}; median length {:.4}, where direction's weight reaches {}; \
             radial weight {}; stages: {}; lottery {}",
            dc.pairs,
            dc.distance_median,
            dc.angle_median_deg,
            dc.radial_median,
            dc.length_median,
            dc.weight_cap,
            dc.radial_weight,
            match (dir_shaping, dir_flow) {
                (true, true) => "B shaping and C flow",
                (true, false) => "B shaping only; C flow by distance",
                _ => "C flow only; B shaping by distance",
            },
            dir.direction_lottery().tag(),
        ),
        (Similarity::Direction, None) => {
            println!("similarity: direction asked for, but this library has no direction constants -- DISTANCE IN FORCE")
        }
    }
    if nearest > 0 {
        let n = found.derived.len().max(1) as f64;
        let mean = |g: fn(&Tuning) -> f64| found.derived.iter().map(|d| g(&d.tuning)).sum::<f64>() / n;
        println!(
            "nearest {nearest} ({weight_by} weights, {mean_by} means, cooldown x{} where no artist is tuned): {} recordings take their values from the nearest of {} fully tuned, \
             in {derived_s:.1} s; {} without flavor and {} passages without a recording keep the defaults; \
             derived means {:.4}/{:.4}/{:.4}",
            rule.untuned_artist_rotation,
            found.derived.len(),
            found.sources,
            found.no_flavor,
            found.no_recording,
            mean(|t| t.rotation),
            mean(|t| t.recovery),
            mean(|t| t.restraint),
        );
    }

    let mut rng = Rng::seeded(seed);
    let mut recent: Vec<i64> = Vec::new();
    let mut plays: Vec<Play> = Vec::new();
    let mut relaxed_n = 0usize;
    let mut stopped: Option<i64> = None;
    // Time spent in Pause slots `[SPEC-PAU-070]`, as a listener who never
    // pressed Play there would have it: no picks, and play again when the
    // next music slot comes on air.
    let mut paused_s: i64 = 0;
    let pause_slots = dir.programme().slots().iter().filter(|p| p.pause).count();
    println!(
        "pause slots: {}",
        match pause_slots {
            0 => "none in the programme; every hour plays".to_string(),
            n => format!("{n} in the programme; nothing is picked while one is on air, as if Play were never pressed"),
        }
    );
    let mut t = start;
    let mut next_report = start + 30 * 86_400;
    let tr = Instant::now();
    while t < end {
        match dir.programme().pause_ends(t) {
            PauseEnd::NotPaused => {}
            PauseEnd::At(resume) => {
                let resume = resume.min(end);
                paused_s += resume - t;
                t = resume;
                continue;
            }
            PauseEnd::Never => {
                eprintln!("a Pause slot at {t} never ends -- held by hand, or no music slot -- so the run stops here");
                stopped = Some(t);
                break;
            }
        }
        let tail = recent.last().copied();
        let (decision, relaxed) = match dir.decide(t, &mut rng, &recent, tail) {
            Some(x) => (Some(x), false),
            None => (dir.decide_relaxed(t, &mut rng, &recent), true),
        };
        let Some(decision) = decision else {
            eprintln!("nothing to choose at {t}; the run stops here, and says so in `runs.stopped_at`");
            stopped = Some(t);
            break;
        };
        let pid = decision.entry.passage_id;
        relaxed_n += usize::from(relaxed);
        let place = serde_json::to_value(decision.why.place)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| format!("{:?}", decision.why.place));
        plays.push(Play { at: t, passage_id: pid, relaxed, place });
        if let Some(note) = dir.note_queued(pid, t) {
            dir.settle(note);
        }
        recent.push(pid);
        if recent.len() > depth {
            recent.remove(0);
        }
        t += (dir.passage_ms(pid).unwrap_or(180_000) / 1000).max(1) as i64;
        if t >= next_report {
            eprintln!(
                "  day {:3}: {} picks, {:.0} s so far",
                (t - start) / 86_400,
                plays.len(),
                tr.elapsed().as_secs_f64()
            );
            next_report += 30 * 86_400;
        }
    }
    let elapsed = t0.elapsed().as_secs_f64();

    let run_id = write_results(
        &out,
        &Results {
            label: &label,
            db: &db,
            library: &library,
            start,
            end,
            offset_min: offset / 60,
            days,
            seed,
            reserve,
            depth,
            profanity: tolerance.get(),
            artist_scale: policy.artist_scale.get(),
            recording_scale: policy.recording_scale.get(),
            defaults,
            changed: &changed,
            nearest,
            weight_by: &weight_by,
            mean_by: &mean_by,
            untuned_artist_cooldown: rule.untuned_artist_rotation,
            similarity,
            direction_stages: &stages_arg,
            found: &found,
            relaxed: relaxed_n,
            stopped,
            elapsed,
            paused_s,
        },
        &dir,
        &lib,
        &plays,
    )
    .unwrap_or_else(|e| {
        eprintln!("cannot write the results to {}: {e}", out.display());
        std::process::exit(1);
    });

    let distinct: std::collections::HashSet<i64> = plays.iter().map(|p| p.passage_id).collect();
    let eligible = dir.entries().filter(|e| !dir.is_held(e.passage_id)).count();
    println!(
        "run {run_id}: {} picks, {} distinct passages of {eligible} not held ({:.1}% never played), \
         {relaxed_n} relaxed, {:.0} s",
        plays.len(),
        distinct.len(),
        100.0 * (eligible.saturating_sub(distinct.len())) as f64 / eligible.max(1) as f64,
        elapsed,
    );
    if paused_s > 0 {
        println!(
            "paused {:.1} h in Pause slots, {:.1} h a day",
            paused_s as f64 / 3600.0,
            paused_s as f64 / 3600.0 / days.max(1) as f64
        );
    }
    if let Some(at) = stopped {
        println!("STOPPED at {at}: the run is shorter than asked -- nothing to choose, or a Pause slot that never ends");
    }
    println!("report: python tools/simreport.py {} report --run {run_id}", out.display());
}

struct Results<'a> {
    label: &'a str,
    db: &'a Path,
    library: &'a Path,
    start: i64,
    end: i64,
    offset_min: i64,
    days: i64,
    seed: u64,
    reserve: bool,
    depth: usize,
    profanity: f64,
    artist_scale: f64,
    recording_scale: f64,
    defaults: DefaultTunings,
    changed: &'a str,
    nearest: usize,
    weight_by: &'a str,
    mean_by: &'a str,
    untuned_artist_cooldown: f64,
    similarity: Similarity,
    direction_stages: &'a str,
    found: &'a NearestTunings,
    relaxed: usize,
    stopped: Option<i64>,
    elapsed: f64,
    /// Seconds spent in Pause slots `[SPEC-PAU-070]`.
    paused_s: i64,
}

/// The run, the catalogue as it saw it, and every pick, in one transaction:
/// a results file holds whole runs or none.
///
/// The Director's rows carry no names -- its bulk load leaves them to the
/// few a session shows -- so each passage is named here by `describe`, the
/// lookup the player makes for what it puts on screen, through the same
/// read-only connection.
fn write_results(
    out: &Path,
    r: &Results,
    dir: &Director,
    lib: &Library,
    plays: &[Play],
) -> rusqlite::Result<i64> {
    let mut conn = Connection::open(out)?;
    conn.execute_batch(SCHEMA)?;
    // Columns added after the first runs were written: added in place, so a
    // results file keeps its earlier runs, which read as `--nearest 0`.
    for (table, column, decl) in [
        ("runs", "nearest", "INTEGER NOT NULL DEFAULT 0"),
        ("passages", "derived", "INTEGER NOT NULL DEFAULT 0"),
        ("runs", "nearest_weight", "TEXT NOT NULL DEFAULT 'equal'"),
        ("runs", "nearest_mean", "TEXT NOT NULL DEFAULT 'log'"),
        ("runs", "untuned_artist_cooldown", "REAL NOT NULL DEFAULT 1.0"),
        // Every run before SPEC085 measured by distance alone.
        ("runs", "similarity", "TEXT NOT NULL DEFAULT 'distance'"),
        // κ for a direction run, as the run weighed it; NULL for distance.
        ("runs", "radial_weight", "REAL"),
        // Direction's largest share, and the stages it reached; NULL for distance.
        ("runs", "direction_cap", "REAL"),
        ("runs", "direction_stages", "TEXT"),
        // Direction's lottery, `rank:D` or `score:H`; NULL for distance.
        ("runs", "direction_lottery", "TEXT"),
        // Seconds in Pause slots, picking nothing `[SPEC-PAU-070]`; 0 before them.
        ("runs", "paused_s", "INTEGER NOT NULL DEFAULT 0"),
    ] {
        let has: bool = conn.query_row(
            &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = ?1"),
            [column],
            |row| row.get::<_, i64>(0),
        )? > 0;
        if !has {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}"))?;
        }
    }
    let tx = conn.transaction()?;
    let created: String = tx.query_row("SELECT datetime('now')", [], |row| row.get(0))?;
    let (rec, art) = (r.defaults.recording, r.defaults.artist);
    tx.execute(
        "INSERT INTO runs (label, created_at, build, listener, library, sim_from, sim_until,
             utc_offset_min, days, seed, reserve, queue_depth, profanity, artist_scale,
             recording_scale, rec_rotation, rec_recovery, rec_restraint, art_rotation,
             art_recovery, art_restraint, changed, radio_passages, picks, relaxed, stopped_at,
             elapsed_s, nearest, nearest_weight, nearest_mean, untuned_artist_cooldown, similarity,
             radial_weight, direction_cap, direction_stages, direction_lottery, paused_s)
         VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,
                 ?23,?24,?25,?26,?27,?28,?29,?30,?31,?32,?33,?34,?35,?36,?37)",
        params![
            r.label,
            created,
            lempi_player::GIT,
            r.db.display().to_string(),
            r.library.display().to_string(),
            r.start,
            r.end,
            r.offset_min,
            r.days,
            r.seed as i64,
            r.reserve,
            r.depth as i64,
            r.profanity,
            r.artist_scale,
            r.recording_scale,
            rec.rotation,
            rec.recovery,
            rec.restraint,
            art.rotation,
            art.recovery,
            art.restraint,
            r.changed,
            dir.len() as i64,
            plays.len() as i64,
            r.relaxed as i64,
            r.stopped,
            r.elapsed,
            r.nearest as i64,
            r.weight_by,
            r.mean_by,
            r.untuned_artist_cooldown,
            r.similarity.as_str(),
            (r.similarity == Similarity::Direction)
                .then(|| dir.direction_constants().map(|dc| dc.radial_weight))
                .flatten(),
            (r.similarity == Similarity::Direction)
                .then(|| dir.direction_constants().map(|dc| dc.weight_cap))
                .flatten(),
            (r.similarity == Similarity::Direction).then_some(r.direction_stages),
            (r.similarity == Similarity::Direction).then(|| dir.direction_lottery().tag()),
            r.paused_s,
        ],
    )?;
    let run_id = tx.last_insert_rowid();
    {
        let mut ins = tx.prepare(
            "INSERT INTO passages (run_id, passage_id, uid, mbid, title, artist, artist_mbid, album,
                 duration_ms, held, christmas, hand_rated, artist_rated, rotation, recovery,
                 restraint, derived)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17)",
        )?;
        for e in dir.entries() {
            let pid = e.passage_id;
            let Some((hand, artist, t)) = dir.hand_tuning(pid) else { continue };
            let derived = e.mbid.as_deref().and_then(|m| dir.derived_tuning(m)).is_some();
            let mut e = e.clone();
            lib.describe(&mut e);
            ins.execute(params![
                run_id,
                pid,
                e.passage_uid.map(|u| u.to_string()),
                e.mbid,
                e.title(),
                e.artist().or_else(|| dir.tag_artist(pid).map(str::to_string)),
                e.naming.artist_mbid,
                e.album(),
                e.duration_ms() as i64,
                dir.is_held(pid),
                dir.is_christmas(pid),
                hand,
                artist,
                t.rotation,
                t.recovery,
                t.restraint,
                derived,
            ])?;
        }
        let mut ins = tx.prepare("INSERT INTO plays VALUES (?1,?2,?3,?4,?5,?6)")?;
        for (seq, p) in plays.iter().enumerate() {
            ins.execute(params![run_id, seq as i64, p.at, p.passage_id, p.relaxed, p.place])?;
        }
        if r.nearest > 0 {
            let mut t = tx.prepare("INSERT INTO derived_tunings VALUES (?1,?2,?3,?4,?5)")?;
            let mut n = tx.prepare("INSERT INTO derived_neighbours VALUES (?1,?2,?3,?4,?5)")?;
            for d in &r.found.derived {
                t.execute(params![run_id, d.mbid, d.tuning.rotation, d.tuning.recovery, d.tuning.restraint])?;
                for (rank, (m, dist)) in d.neighbours.iter().enumerate() {
                    n.execute(params![run_id, d.mbid, rank as i64 + 1, m, dist])?;
                }
            }
        }
    }
    tx.commit()?;
    Ok(run_id)
}
