# SPEC086: Pause Slots

**Design Specification — Tier 2 · written and built 2026-12-03**

A Pause slot is a time slot that pauses the player. It comes on air at its start time like any other slot, pauses playback as if Pause had been pressed, and when the next music slot comes on air puts the player back as it was. It needs no seeds.

> **Related:** [SPEC023](SPEC023-domain-vocabulary.md) `[ENT-SLOT-010]` (a time slot) · [SPEC062](SPEC062-named-programmes.md) `[SPEC-PGM-110]` (a programme's fingerprint), `[SPEC-PGM-400]` (the Programme page) · [SPEC009](SPEC009-program-director.md) `[SPEC-DIR-185]` (a slot held by hand) · [SPEC044](SPEC044-echo-mode-control.md) (following another node) · [GUIDE041](../GUIDE041-simulating-a-year-of-play.md) (`playsim`)

---

## 1. What a Pause slot is

**`[SPEC-PAU-010]` A Pause slot is a time slot with its Pause box ticked** (the maintainer, 2026-12-03). It has a name and a start time like any other `[ENT-SLOT-010]`, and is on air from its start until the next slot's. It needs no seeds. Every other slot plays music, and is called a music slot here.

## 2. Coming on air, and going

**`[SPEC-PAU-020]` When a Pause slot comes on air, the player keeps whether it was playing, then pauses. When a music slot comes on air, it puts that back.** A player that was playing plays again; one that was paused stays paused. The pause is the player's own Pause, with the fade a press has.

**`[SPEC-PAU-025]` Pause slots in a row carry what was kept.** Each one that comes on air pauses the player, even after Play was pressed during the one before it. The value kept carries on unchanged to the music slot that ends the run (the maintainer, 2026-12-03).

**`[SPEC-PAU-030]` Play or Pause pressed while a Pause slot is on air is what the end puts back.** Play plays now, and the next music slot leaves it playing. Pause pauses now, if it was not already, and the next music slot leaves it paused. A press counts from anywhere a person presses one: any skin, a Bluetooth key, the touch screen. The engine counts them, and a change in the count is what the player reads as a press. Two pauses are not presses: the slot's own, and the passage editor's, which silences the player so only its preview sounds `[SPEC-SUI-217]`. Each has its own command, and neither is counted.

**`[SPEC-PAU-060]` A slot held by hand is what is in force** `[SPEC-DIR-185]`. Holding a Pause slot, from a skin's slot buttons, pauses now, keeps the state, and puts it back when the hold is let go and a music slot is in force. While a music slot is held, a Pause slot's time does nothing.

**`[SPEC-PAU-080]` A restart in the middle carries on.** What is kept, and the Pause slot it was kept for, is stored in the player's own settings as `pause_slot_held`, `play:<slot>` or `pause:<slot>`. At a start:

- **The same Pause slot is still on air:** the player comes back as it was when it stopped, and the value kept stands.
- **A different Pause slot is on air:** that slot pauses the player, and the value carries on, as `[SPEC-PAU-025]` says.
- **A music slot is on air:** the value kept is put back, as if the Pause slots had just ended.
- **Nothing kept, and a Pause slot on air:** it is as if the slot had just started. The resumed state is kept, and the player pauses.

**Nothing happens while the slot in force is unknown**: before the first Director is built, or while following a node that has not said. Unknown is not music. Taking it for music would play, at every start, a player that a Pause slot had paused.

An edit that makes the slot in force a Pause slot, or adds one whose time has already come, takes effect at the next pass, as a slot coming on air (the maintainer, 2026-12-03).

## 3. Seeds

**`[SPEC-PAU-040]` A Pause slot needs no seeds.** When someone presses Play while one is on air, the Director still picks. It uses the Pause slot's own seeds if it has any. Otherwise it uses those of the nearest earlier slot that has some, by start time and round through midnight, passing over other Pause slots without seeds (`Programme::seeds_slot`). A music slot without seeds is unchanged: it has none.

## 4. The Programme page, and storage

**`[SPEC-PAU-050]` A Pause box in each slot's editor.** Ticking it on a slot with no name yet names the slot "Pause", or "Pause HH:MM" once a slot is already called "Pause" (the maintainer, 2026-12-03). A name a person gave is never changed, and stays editable. The player names an unnamed Pause slot the same way when one is saved or arrives from the hub, so a skin's slot buttons always have a name to show. A Pause slot's range reads "· paused". With no seeds, it says that a Play uses the seeds of the slot before it.

**`[SPEC-PAU-035]` Storage, and the fingerprint.**

- **Storage.** `listener_programs.pause`, `INTEGER NOT NULL DEFAULT 0`, is added in place to a file made before it, so every slot that file had plays music. A file no build with Pause slots has opened has no column. The Director and the hub's tool both read it as all music.
- **Fingerprint.** In the canonical form `[SPEC-PGM-110]` a Pause slot carries `"pause":true`, sorted between `name` and `seeds`, and no other slot carries the key. So every programme made before Pause slots keeps the fingerprint it had, and no node is asked about one it already runs. `programme.rs` and `tools/programmes.py` are tested against one example, and against a fingerprint pinned from before.
- **Slot ids.** A change of the flag alone keeps a slot's id, as a rename does `[SPEC-PGM-125]`.
- **Older builds.** A node on a build before Pause slots reads one as a music slot without seeds, and plays through it (the maintainer, 2026-12-03). Deploy everywhere before a programme with Pause slots is handed out.

## 5. Followers

**`[SPEC-PAU-090]` A follower pauses with its leader.**

- **What the leader publishes.** A node's snapshot carries `pause_slot`: the Pause slot holding it, or `null` while music plays.
- **What the follower does.** It reads that slot and the leader's `playing`, and treats the leader's Pause slot as its own: it keeps its own state, pauses, and puts its own state back when the leader's slot ends.
- **The leader playing or pausing during its Pause slot.** A follower plays or pauses with it, as when someone presses Play on the leader.
- **The follower's own Pause slots do nothing while it follows** (the maintainer, 2026-12-03).
- **Chains.** A node that follows publishes its leader's Pause slot as its own, so a chain passes it on.
- **A follower that loses its leader** stays as it is until it hears again.

Before this, a follower never paused when its leader did.

## 6. Simulation

**`[SPEC-PAU-070]` `playsim` honours Pause slots** (the maintainer, 2026-12-03). It assumes a listener who never presses Play during one.

- **While a Pause slot is on air, nothing is picked.** The run moves to the start of the next music slot (`Programme::pause_ends`). The passage playing as a Pause slot comes on air plays to its end; the player would pause it part way.
- **A Pause slot that never ends** stops the run, and `runs.stopped_at` says where. That is one held by hand, or a programme of only Pause slots.
- **The time paused** goes in `runs.paused_s`, and the run's summary says it in hours a day.

*Checked 2026-12-03 on a copy of the hub's pair of 2026-11-30 with Pause slots at 00:30 and 02:00 before Soft at 04:00:* three days paused 10.4 h, 3.5 h a night. No pick started between 00:30 and 04:00, and each night resumed at 04:00:00.

## 7. Open

**`[SPEC-PAU-900]` Not done:**

- **The phone's own screens.** A phone runs the same player, so its playback pauses for a Pause slot like any node's once it runs a build with them. Its notification and media session show it paused, and say nothing of why.
- **The skins say nothing of it.** A paused player shows paused. Saying "paused by Night until 04:00" is not built.
- **An MPD guest.** While an MPD guest is the side playing, the slot's pause goes to Lempi's own engine, which is not sounding.

---

**Traceability:** `[SPEC-PAU-010..900]` · cites no requirement · footer added 2026-12-10 from the document's own tags
