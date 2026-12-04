//! Pause slots `[SPEC-PAU-010]`: what the player does when one comes on air,
//! while it is, and when it goes.
//!
//! A pure state machine, asked once a pass by the host loop with what the
//! pass saw, and answering what to do. It holds one thing: the play/pause
//! state to put back when the Pause slots end, and which Pause slot it was
//! last set for. The host keeps that in the store, so a restart in the middle
//! of a Pause slot carries on rather than starting again `[SPEC-PAU-080]`.
//!
//! - **A Pause slot comes on air** from a music slot: remember whether the
//!   player was playing, and pause it `[SPEC-PAU-020]`.
//! - **Another Pause slot follows it**: keep what is remembered, and pause
//!   again -- a Play pressed during the first does not cancel the second's
//!   pause, but is what the end puts back `[SPEC-PAU-025]`.
//! - **Play or Pause pressed while one is on air**: that becomes what is
//!   remembered `[SPEC-PAU-030]`. The press itself the engine has already
//!   carried out.
//! - **A music slot comes on air**: put back what is remembered, and forget
//!   it `[SPEC-PAU-020]`.
//!
//! While following, the slot is the leader's, and a change in whether the
//! leader plays is mirrored, so a follower pauses and plays with it
//! `[SPEC-PAU-090]`.

/// What to put back when the Pause slots end, and the Pause slot it was last
/// set for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Held {
    pub slot: i64,
    pub play: bool,
}

impl Held {
    /// As the store keeps it: `play:<slot>` or `pause:<slot>`.
    pub fn to_setting(self) -> String {
        format!("{}:{}", if self.play { "play" } else { "pause" }, self.slot)
    }

    pub fn from_setting(v: &str) -> Option<Self> {
        let (state, slot) = v.trim().split_once(':')?;
        let play = match state {
            "play" => true,
            "pause" => false,
            _ => return None,
        };
        Some(Held { slot: slot.parse().ok()?, play })
    }
}

/// What the host should send the engine. Never a person's press: the
/// engine counts those, and these must not be counted as one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Pause,
    Play,
}

/// What one pass saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seen {
    /// The Pause slot in force, after any hold `[SPEC-PAU-060]`; `None` when
    /// what is in force plays music. While following, the leader's.
    pub slot: Option<i64>,
    /// Whether the engine is playing now.
    pub playing: bool,
    /// The engine's count of Play/Pause presses. A change since the last pass
    /// is a person's press.
    pub presses: u64,
    /// Whether the leader plays, while following; `None` otherwise.
    pub leader_playing: Option<bool>,
}

/// What one pass decided.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Step {
    pub act: Option<Act>,
    /// What is remembered changed, and the store should keep the new value.
    pub changed: bool,
}

#[derive(Debug, Default)]
pub struct PauseSlots {
    held: Option<Held>,
    presses: Option<u64>,
    leader_playing: Option<bool>,
}

impl PauseSlots {
    /// Starting from what the store kept, if anything `[SPEC-PAU-080]`.
    pub fn new(held: Option<Held>) -> Self {
        PauseSlots { held, presses: None, leader_playing: None }
    }

    pub fn held(&self) -> Option<Held> {
        self.held
    }

    pub fn pass(&mut self, s: Seen) -> Step {
        let pressed = self.presses.is_some_and(|p| p != s.presses);
        self.presses = Some(s.presses);
        let leader_moved = matches!((self.leader_playing, s.leader_playing), (Some(a), Some(b)) if a != b);
        self.leader_playing = s.leader_playing;
        let pause_if_playing = || s.playing.then_some(Act::Pause);
        match (self.held, s.slot) {
            (None, None) => Step::default(),
            // A Pause slot comes on air: what the player was doing is what
            // the end puts back.
            (None, Some(slot)) => {
                self.held = Some(Held { slot, play: s.playing });
                Step { act: pause_if_playing(), changed: true }
            }
            // The next Pause slot: what is remembered carries over, and it
            // pauses again. A press in the same pass still counts.
            (Some(h), Some(slot)) if h.slot != slot => {
                let play = if pressed { s.playing } else { h.play };
                self.held = Some(Held { slot, play });
                Step { act: pause_if_playing(), changed: true }
            }
            (Some(h), Some(_)) => {
                let mut step = Step::default();
                if pressed && h.play != s.playing {
                    self.held = Some(Held { play: s.playing, ..h });
                    step.changed = true;
                }
                // A leader that starts or stops playing during its Pause
                // slot takes its followers with it.
                if leader_moved {
                    step.act = match s.leader_playing {
                        Some(true) if !s.playing => Some(Act::Play),
                        Some(false) if s.playing => Some(Act::Pause),
                        _ => None,
                    };
                }
                step
            }
            // A music slot comes on air: put back what was remembered.
            (Some(h), None) => {
                self.held = None;
                let act = match (h.play, s.playing) {
                    (true, false) => Some(Act::Play),
                    (false, true) => Some(Act::Pause),
                    _ => None,
                };
                Step { act, changed: true }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(slot: Option<i64>, playing: bool, presses: u64) -> Seen {
        Seen { slot, playing, presses, leader_playing: None }
    }

    /// Playing into a Pause slot: paused, and played again at the next music
    /// slot `[SPEC-PAU-020]`.
    #[test]
    fn a_pause_slot_pauses_and_the_next_music_slot_plays_again() {
        let mut p = PauseSlots::new(None);
        assert_eq!(p.pass(seen(None, true, 0)), Step::default());
        assert_eq!(p.pass(seen(Some(7), true, 0)), Step { act: Some(Act::Pause), changed: true });
        assert_eq!(p.held(), Some(Held { slot: 7, play: true }));
        assert_eq!(p.pass(seen(Some(7), false, 0)), Step::default(), "and stays paused");
        assert_eq!(p.pass(seen(None, false, 0)), Step { act: Some(Act::Play), changed: true });
        assert_eq!(p.held(), None);
    }

    /// Paused into a Pause slot: nothing to do, and the end leaves it paused.
    #[test]
    fn a_player_already_paused_stays_paused_after() {
        let mut p = PauseSlots::new(None);
        p.pass(seen(None, false, 0));
        assert_eq!(p.pass(seen(Some(7), false, 0)), Step { act: None, changed: true });
        assert_eq!(p.pass(seen(None, false, 0)), Step { act: None, changed: true });
    }

    /// Play pressed during a Pause slot plays, and is what the end keeps;
    /// Pause pressed after it is what the end keeps instead `[SPEC-PAU-030]`.
    #[test]
    fn a_press_during_the_slot_is_what_the_end_puts_back() {
        let mut p = PauseSlots::new(None);
        p.pass(seen(None, false, 0));
        p.pass(seen(Some(7), false, 0));
        assert_eq!(p.pass(seen(Some(7), true, 1)), Step { act: None, changed: true }, "Play pressed");
        assert_eq!(p.held(), Some(Held { slot: 7, play: true }));
        assert_eq!(p.pass(seen(None, true, 1)), Step { act: None, changed: true }, "already playing");
        // And the other way.
        let mut p = PauseSlots::new(None);
        p.pass(seen(None, true, 0));
        p.pass(seen(Some(7), true, 0));
        p.pass(seen(Some(7), false, 0));
        assert!(!p.pass(seen(Some(7), true, 1)).changed, "Play: already what the end puts back");
        assert!(p.pass(seen(Some(7), false, 2)).changed, "then Pause");
        assert_eq!(p.pass(seen(None, false, 2)), Step { act: None, changed: true }, "stays paused");
    }

    /// A second Pause slot pauses again even after Play was pressed in the
    /// first, and carries what was remembered on to its own end
    /// `[SPEC-PAU-025]`.
    #[test]
    fn consecutive_pause_slots_carry_the_state_and_each_pauses() {
        let mut p = PauseSlots::new(None);
        p.pass(seen(None, false, 0));
        p.pass(seen(Some(1), false, 0));
        p.pass(seen(Some(1), true, 1)); // Play pressed in the first
        assert_eq!(p.pass(seen(Some(2), true, 1)), Step { act: Some(Act::Pause), changed: true });
        assert_eq!(p.held(), Some(Held { slot: 2, play: true }), "Play carried on");
        assert_eq!(p.pass(seen(None, false, 1)), Step { act: Some(Act::Play), changed: true });
        // A Pause pressed in the second is what its end keeps.
        let mut p = PauseSlots::new(None);
        p.pass(seen(None, true, 0));
        p.pass(seen(Some(1), true, 0));
        p.pass(seen(Some(2), false, 0));
        p.pass(seen(Some(2), true, 1));
        p.pass(seen(Some(2), false, 2));
        assert_eq!(p.pass(seen(None, false, 2)).act, None);
    }

    /// A restart in a Pause slot carries on: what the store kept is kept, and
    /// nothing is done until the slot changes `[SPEC-PAU-080]`.
    #[test]
    fn a_restart_carries_on_from_what_was_kept() {
        let mut p = PauseSlots::new(Some(Held { slot: 7, play: true }));
        assert_eq!(p.pass(seen(Some(7), false, 40)), Step::default(), "the same slot: as it was");
        assert_eq!(p.pass(seen(None, false, 40)), Step { act: Some(Act::Play), changed: true });
        // Kept for a slot that ended while the player was off.
        let mut p = PauseSlots::new(Some(Held { slot: 7, play: true }));
        assert_eq!(p.pass(seen(None, false, 0)).act, Some(Act::Play));
        // Nothing kept, and a Pause slot on air at the start: it starts now.
        let mut p = PauseSlots::new(None);
        assert_eq!(p.pass(seen(Some(7), true, 3)), Step { act: Some(Act::Pause), changed: true });
        assert_eq!(p.held(), Some(Held { slot: 7, play: true }));
    }

    /// While following: the leader's Pause slot pauses this node, a leader
    /// that plays again during it plays this one, and its end puts this
    /// node's own state back `[SPEC-PAU-090]`.
    #[test]
    fn a_follower_pauses_and_plays_with_its_leader() {
        let f = |slot, playing, leader| Seen { slot, playing, presses: 0, leader_playing: Some(leader) };
        let mut p = PauseSlots::new(None);
        p.pass(f(None, true, true));
        assert_eq!(p.pass(f(Some(5), true, false)).act, Some(Act::Pause));
        assert_eq!(p.pass(f(Some(5), false, false)).act, None);
        assert_eq!(p.pass(f(Some(5), false, true)).act, Some(Act::Play), "the leader plays again");
        assert_eq!(p.pass(f(Some(5), true, false)).act, Some(Act::Pause), "and pauses");
        assert_eq!(p.pass(f(None, false, true)).act, Some(Act::Play), "the end: this node's own, playing");
    }

    #[test]
    fn what_is_kept_reads_back() {
        for h in [Held { slot: 7, play: true }, Held { slot: -3, play: false }] {
            assert_eq!(Held::from_setting(&h.to_setting()), Some(h));
        }
        for bad in ["", "play", "maybe:3", "play:x"] {
            assert_eq!(Held::from_setting(bad), None, "{bad:?}");
        }
    }
}
