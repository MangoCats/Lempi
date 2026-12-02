//! Rewind: a pointer into the Play History, and the press that plays what it
//! names `[SPEC-REW-010]`.
//!
//! Its own module because it belongs to neither side of the line it sits on.
//! The engine cuts, but owns no library and must not learn to look a passage
//! up; the session owns the library, but not the backend's queue. This holds
//! the pointer, reads the history, resolves the row it names into a
//! `QueueEntry`, and hands that to whichever backend is live -- on the
//! playback thread, once a pass, beside the seek and the switch.
#![deny(clippy::print_stdout, clippy::print_stderr)]

use crate::db::{HistKey, HistRow, Library};
use crate::switch::Backend;

/// What the skins and the phone are told `[SPEC-REW-060]`, `[SPEC-REW-070]`.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct RewindView {
    pub available: bool,
    /// Why Rew is disabled, as the button's tooltip says it. `None` when it
    /// is not.
    pub reason: Option<&'static str>,
    /// The history row the next press plays -- `"play"` or `"skip"`, and the
    /// row's id in its own table -- for the panel's ⟲. Only while available:
    /// a marker on a row a disabled button cannot reach would be a promise.
    pub next_kind: Option<&'static str>,
    pub next_id: Option<i64>,
}

/// Rows read at a time while looking for one that is eligible.
const PAGE: i64 = 64;
/// Pages looked through before saying there is nothing to go back to. Rows
/// are passed over only for a passage on air, already queued, or gone from
/// the catalogue `[SPEC-REW-035]`, and the queue's own limit bounds the
/// second at a hundred.
const PAGES: usize = 8;

/// What is in the way of the next row, as the pointer last found it.
#[derive(Debug, Clone, PartialEq)]
enum Next {
    /// This row, naming this passage in the catalogue.
    Row(HistRow, i64),
    /// Nothing eligible is left behind the pointer.
    End,
    /// The history could not be read: said, not mistaken for an empty one.
    Unreadable,
}

/// The Rewind pointer, and what it currently leads to `[SPEC-REW-030]`.
pub struct Rewinder {
    /// The row the last press played; `None` is the top of the history.
    pointer: Option<HistKey>,
    next: Next,
    /// The session's departure count when last read. A change is a passage
    /// finishing or being skipped, which returns the pointer to the top.
    departures: u64,
    /// The passages `next` was chosen around: on air, sounding and queued.
    seen: Vec<i64>,
    queued: usize,
    stale: bool,
}

impl Default for Rewinder {
    fn default() -> Self {
        Self::new()
    }
}

impl Rewinder {
    pub fn new() -> Self {
        Self { pointer: None, next: Next::End, departures: 0, seen: Vec::new(), queued: 0, stale: true }
    }

    /// One pass of the playback thread: follow what changed, answer a press
    /// if there was one, and say what Rew can do now.
    ///
    /// `on_air` is the passage the listener hears, from the published state.
    /// For the last ring's depth of every passage it has left the mixer, so
    /// `sounding_ids` alone would miss it and a press could replay the song
    /// being heard.
    pub fn pass(
        &mut self,
        lib: &Library,
        backend: &mut dyn Backend,
        departures: u64,
        on_air: Option<i64>,
        asked: bool,
        following: bool,
    ) -> RewindView {
        if departures != self.departures {
            self.departures = departures;
            self.pointer = None;
            self.stale = true;
        }
        self.look(backend, on_air);
        if self.stale {
            self.next = self.find(lib);
            self.stale = false;
        }
        let refusal = self.refusal(backend, following);
        if asked {
            match refusal {
                Some(why) => tracing::info!("rewind: pressed, and refused: {why}"),
                None => self.press(lib, backend, on_air),
            }
        }
        self.view(self.refusal(backend, following))
    }

    /// Note what is on air and queued, and whether it moved since `next` was
    /// chosen around it.
    fn look(&mut self, backend: &dyn Backend, on_air: Option<i64>) {
        let queued = backend.queued_ids();
        let mut seen = backend.sounding_ids();
        seen.extend(on_air);
        self.queued = queued.len();
        seen.extend(queued);
        seen.sort_unstable();
        seen.dedup();
        if seen != self.seen {
            self.seen = seen;
            self.stale = true;
        }
    }

    /// The first eligible row behind the pointer `[SPEC-REW-020]`,
    /// `[SPEC-REW-035]`.
    fn find(&self, lib: &Library) -> Next {
        let mut after = self.pointer;
        for _ in 0..PAGES {
            let rows = match lib.rewind_rows(after.as_ref(), PAGE) {
                Ok(r) => r,
                Err(e) => {
                    tracing::warn!("rewind: the play history could not be read: {e}");
                    return Next::Unreadable;
                }
            };
            let Some(last) = rows.last().map(|r| r.key) else { return Next::End };
            for row in rows {
                let Some(id) = row.passage_uid.as_ref().and_then(|u| lib.number_of(u).ok().flatten()) else {
                    continue;
                };
                if self.seen.binary_search(&id).is_err() {
                    return Next::Row(row, id);
                }
            }
            after = Some(last);
        }
        Next::End
    }

    /// Why Rew cannot be pressed now, if it cannot `[SPEC-REW-060]`.
    fn refusal(&self, backend: &dyn Backend, following: bool) -> Option<&'static str> {
        if !backend.can_rewind() {
            Some("Rewind needs Lempi's own player; the guest playing now cannot")
        } else if following {
            Some("This node follows another, and plays that node's queue")
        } else if self.queued >= crate::REWIND_QUEUE_LIMIT {
            Some("Coming Up already holds 100 passages")
        } else {
            match self.next {
                Next::Row(..) => None,
                Next::End => Some("Nothing earlier in the play history to go back to"),
                Next::Unreadable => Some("The play history could not be read"),
            }
        }
    }

    /// Play the row the pointer leads to, and move the pointer past it
    /// `[SPEC-REW-010]`.
    ///
    /// A row whose passage cannot be built into an entry is passed over and
    /// the next tried, a few at most: a press should land on something, and
    /// a run of broken rows is a catalogue fault the log is the place for.
    fn press(&mut self, lib: &Library, backend: &mut dyn Backend, on_air: Option<i64>) {
        for _ in 0..4 {
            let Next::Row(row, id) = self.next.clone() else { return };
            self.pointer = Some(row.key);
            match lib.passage(id) {
                Ok(mut e) => {
                    lib.describe(&mut e);
                    if let Some(t) = lib.stored_tags(id) {
                        e.naming.apply_tags(t);
                    }
                    // The listener's own pick `[SPEC-REW-055]`.
                    e.selected_by = Some("user".into());
                    tracing::info!("rewind: {} row {} -> passage {id}", row.key.kind.as_str(), row.key.row_id);
                    if !backend.rewind(e) {
                        tracing::warn!("rewind: the live backend did not take it");
                    }
                    break;
                }
                Err(err) => {
                    tracing::warn!("rewind: passage {id} from {} row {} cannot be read ({err}); trying the next",
                                   row.key.kind.as_str(), row.key.row_id);
                    self.next = self.find(lib);
                }
            }
        }
        // The pointer moved and the queue grew: what the next press plays is
        // decided now, so the marker moves with the press, not a pass later.
        self.look(backend, on_air);
        self.next = self.find(lib);
        self.stale = false;
    }

    #[cfg(test)]
    fn pointer(&self) -> Option<HistKey> {
        self.pointer
    }

    fn view(&self, refusal: Option<&'static str>) -> RewindView {
        match (&self.next, refusal) {
            (Next::Row(row, _), None) => RewindView {
                available: true,
                reason: None,
                next_kind: Some(row.key.kind.as_str()),
                next_id: Some(row.key.row_id),
            },
            (_, reason) => RewindView { available: false, reason, next_kind: None, next_id: None },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::playback::Playback;
    use crate::queue::QueueEntry;

    /// A backend holding a queue of passage ids, taking a rewind by putting
    /// the passage in front, as the engine's queue does.
    struct Fake {
        queued: Vec<i64>,
        on_air: Option<i64>,
        can: bool,
    }

    impl Playback for Fake {
        fn capabilities(&self) -> crate::playback::Capabilities {
            crate::playback::Capabilities::FULL
        }
        fn enqueue(&mut self, e: QueueEntry) {
            self.queued.push(e.passage_id);
        }
        fn queued_ids(&self) -> Vec<i64> {
            self.queued.clone()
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
        fn can_rewind(&self) -> bool {
            self.can
        }
        fn rewind(&mut self, e: QueueEntry) -> bool {
            assert_eq!(e.selected_by.as_deref(), Some("user"), "the listener's own pick [SPEC-REW-055]");
            self.queued.insert(0, e.passage_id);
            true
        }
        fn tick(&mut self) -> usize {
            0
        }
        fn is_shutdown(&self) -> bool {
            false
        }
    }
    impl crate::switch::FadeOut for Fake {
        fn fade_out(&mut self, _ms: u64) -> crate::switch::Stopped {
            crate::switch::Stopped::Cut
        }
    }
    impl crate::switch::Publish for Fake {
        fn publish(&mut self, _p: &crate::switch::Published<'_>) {}
    }
    impl crate::switch::Progress for Fake {
        fn head_position(&self) -> Option<(i64, u64)> {
            self.on_air.map(|id| (id, 1_000))
        }
    }

    /// A pair from the real schema, passages 1 to 6 in the catalogue, and the
    /// listener's history as given: `(at, kind, passage)`.
    fn pair(name: &str, history: &[(i64, &str, i64)]) -> (Library, [std::path::PathBuf; 2]) {
        let dir = std::env::temp_dir();
        let listener = dir.join(format!("lempi-rew-{name}-{}-l.db", std::process::id()));
        let library = dir.join(format!("lempi-rew-{name}-{}-c.db", std::process::id()));
        for p in [&listener, &library] {
            let _ = std::fs::remove_file(p);
        }
        crate::db::create_pair_if_absent(&listener, &library).unwrap();
        let c = rusqlite::Connection::open(&library).unwrap();
        c.execute(
            "INSERT INTO files (file_id, audio_md5, path, size_bytes, mtime, format, duration_ms, first_seen, last_seen)
             VALUES (1, 'x', '/m/a.flac', 1, 0, 'flac', 600000, '', '')",
            [],
        )
        .unwrap();
        for n in 1..=6 {
            c.execute(
                "INSERT INTO passages (passage_id, file_id, kind, start_ms, end_ms, boundary_src, passage_uid)
                 VALUES (?1, 1, 'radio', ?2, ?2 + 90000, 'test', ?3)",
                rusqlite::params![n, (n - 1) * 90_000, crate::test_catalogue::uid(n)],
            )
            .unwrap();
        }
        let l = rusqlite::Connection::open(&listener).unwrap();
        for &(at, kind, n) in history {
            let sql = if kind == "play" {
                "INSERT INTO listener_play_history (played_at, passage_uid) VALUES (?1, ?2)"
            } else {
                "INSERT INTO listener_rejections (rejected_at, kind, passage_uid) VALUES (?1, 'skip', ?2)"
            };
            l.execute(sql, rusqlite::params![at, crate::test_catalogue::uid(n)]).unwrap();
        }
        (Library::open_split(&listener, &library).unwrap(), [listener, library])
    }

    fn row(v: &RewindView) -> Option<(&'static str, i64)> {
        v.next_kind.zip(v.next_id)
    }

    /// **Back one row a press, played or skipped, and to the top at a
    /// departure** `[SPEC-REW-020]`, `[SPEC-REW-030]`.
    #[test]
    fn the_pointer_walks_back_and_returns_to_the_top_when_a_passage_departs() {
        let (lib, files) = pair("walk", &[(100, "play", 1), (200, "skip", 2), (300, "play", 3)]);
        let mut b = Fake { queued: Vec::new(), on_air: Some(4), can: true };
        let mut r = Rewinder::new();

        let v = r.pass(&lib, &mut b, 0, Some(4), false, false);
        assert_eq!(row(&v), Some(("play", 2)), "the newest row: passage 3's play, play_id 2");
        assert!(r.pointer().is_none(), "at the top until pressed");

        let v = r.pass(&lib, &mut b, 0, Some(4), true, false);
        assert_eq!(b.queued, vec![3]);
        assert_eq!(row(&v), Some(("skip", 1)), "a skip is as eligible as a play");

        let v = r.pass(&lib, &mut b, 0, Some(4), true, false);
        assert_eq!(b.queued, vec![2, 3]);
        assert_eq!(row(&v), Some(("play", 1)));

        let v = r.pass(&lib, &mut b, 0, Some(4), true, false);
        assert_eq!(b.queued, vec![1, 2, 3]);
        assert!(!v.available, "nothing earlier is left");
        assert_eq!(v.reason, Some("Nothing earlier in the play history to go back to"));
        assert_eq!(row(&v), None, "and no marker on a row it cannot reach");

        // Passage 4 finishes and 1 takes the air: a departure, so back to the
        // top, where 4's own play now is.
        let l = rusqlite::Connection::open(&files[0]).unwrap();
        l.execute("INSERT INTO listener_play_history (played_at, passage_uid) VALUES (400, ?1)",
                  [crate::test_catalogue::uid(4)]).unwrap();
        b.queued = vec![2, 3];
        b.on_air = Some(1);
        let v = r.pass(&lib, &mut b, 1, Some(1), false, false);
        assert!(r.pointer().is_none());
        assert_eq!(row(&v), Some(("play", 3)), "passage 4's play, the newest row");
        drop((lib, l));
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    }

    /// **A row is passed over for a passage on air or already queued**
    /// `[SPEC-REW-035]`, so no passage is played twice. On air is the
    /// published passage, which in its last ring's depth the mixer no longer
    /// holds.
    #[test]
    fn a_passage_on_air_or_queued_is_passed_over() {
        let (lib, files) = pair("over", &[(100, "play", 1), (200, "play", 2), (300, "play", 3)]);
        let mut b = Fake { queued: vec![2], on_air: None, can: true };
        let mut r = Rewinder::new();
        // 3 is heard but has left the mixer; 2 is waiting.
        let v = r.pass(&lib, &mut b, 0, Some(3), false, false);
        assert_eq!(row(&v), Some(("play", 1)));
        b.queued = vec![2, 1];
        let v = r.pass(&lib, &mut b, 0, Some(3), false, false);
        assert!(!v.available, "every row names a passage on air or queued");
        drop(lib);
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    }

    /// **Disabled where it cannot be honoured, saying why, and a press there
    /// does nothing** `[SPEC-REW-060]`.
    #[test]
    fn rew_is_refused_where_it_cannot_be_honoured() {
        let (lib, files) = pair("refuse", &[(100, "play", 1)]);
        let mut r = Rewinder::new();

        let mut guest = Fake { queued: Vec::new(), on_air: Some(2), can: false };
        let v = r.pass(&lib, &mut guest, 0, Some(2), true, false);
        assert!(!v.available && v.reason.is_some_and(|w| w.contains("guest")));
        assert!(guest.queued.is_empty(), "a refused press changes nothing");

        let mut b = Fake { queued: Vec::new(), on_air: Some(2), can: true };
        let v = r.pass(&lib, &mut b, 0, Some(2), true, true);
        assert!(!v.available && v.reason.is_some_and(|w| w.contains("follows")));
        assert!(b.queued.is_empty());

        b.queued = (10..10 + crate::REWIND_QUEUE_LIMIT as i64).collect();
        let v = r.pass(&lib, &mut b, 0, Some(2), true, false);
        assert!(!v.available && v.reason.is_some_and(|w| w.contains("100")));
        assert_eq!(b.queued.len(), crate::REWIND_QUEUE_LIMIT);

        b.queued.pop();
        let v = r.pass(&lib, &mut b, 0, Some(2), false, false);
        assert!(v.available, "one under the limit");
        drop(lib);
        for f in files {
            let _ = std::fs::remove_file(f);
        }
    }
}
