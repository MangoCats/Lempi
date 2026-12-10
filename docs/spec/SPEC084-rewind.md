# SPEC084: Rewind

**Design Specification — Tier 2 · written and built 2026-12-02**

Rewind plays again the passage heard before this one, and puts the passage it interrupts back at the front of Coming Up, to play from its start once the rewound one has finished. Each further press goes one passage further back, so pressing it three times replays the last three passages in their original order.

> **Related:** [REQ003](REQ003-audio-playback.md) `[REQ-AUD-158]`, `[REQ-AUD-162]` (the skip's cut, which Rewind uses) · [SPEC031](SPEC031-play-frequency.md) `[SPEC-PLAY-010]` (what counts as a play) · `[SPEC-PLAY-050]` (skip suppression) · `[REQ-VIS-250]` (the Play History panel) · [IMPL019](../IMPL019-native-bluetooth-controls.md) `[IMPL-BT-050]` (the appliances' Bluetooth keys) · [REQ007](REQ007-android.md) `[REQ-AND-130]` (the phone's media controls)

---

## 1. What a press does

**`[SPEC-REW-010]` Rew starts the passage the Rewind pointer names, and the interrupted passage goes back to the front of the queue.** The press:

1. Puts the passage the pointer names `[SPEC-REW-030]` at the front of the queue, where it is opened and decoded like any passage prepared to play next `[REQ-AUD-160]`.
2. Moves the pointer one row further back.
3. Waits until the passage is decoded far enough to start smoothly `[SPEC-REW-040]`, then cuts exactly as Skip does: the same fade, the same lead `[REQ-AUD-158]`, `[REQ-AUD-162]`.
4. At the cut, puts the passage that was being heard back in the queue directly behind the rewound one, to play from its start in the normal crossfaded way when the rewound passage ends.

Playback has two states, and Rewind adds none `[REQ-AUD-142]`. A press while paused does what a skip while paused does.

A press before a resumed passage has sounded uses up its resume point `[REQ-AUD-140]`. That passage is the one interrupted, so it plays again from its start. *Found on the desktop 2026-12-02, before it was ever pressed:* the first admission takes the resume offset, whatever passage it admits, so the rewound passage would have opened 27 s in.

## 2. Which passages it can reach

**`[SPEC-REW-020]` Every row of the Play History panel is eligible, played or skipped, however briefly it was heard.** The panel lists `listener_play_history` merged with the `'skip'` rows of `listener_rejections` `[REQ-VIS-250]`, and Rewind walks exactly that list. There is no scrobbling threshold. *The maintainer, 2026-12-02:* an earlier draft required the 50% play threshold `[SPEC-PLAY-010]`, and that requirement was dropped before anything was built.

The list is ordered newest first by when the row was written. Rows store whole seconds, so ties are broken explicitly. A skip sorts before a play with the same second, because a play row is written at the play threshold, at least six seconds before its passage can depart. Within one table the higher row id sorts first. The panel uses the same order, so its marker `[SPEC-REW-070]` cannot sit on a neighbouring row.

Rewind reads the two tables separately and merges them. It does not sort their union. *Measured on lempi02w 2026-12-02, 44,083 rows:* the union took 311 ms to return 64 rows, and the player runs that read on its playback thread at every change of queue. Read separately, the plays walk their `played_at` index: 4.2 ms, and the same rows.

Rewind cannot reach a passage that left no row. That is a passage heard with tempo, pitch or a loop that left before the threshold, which counts as neither a play nor a skip `[SPEC-TPL-015]`. It is also a passage handed to another backend `[SPEC-BK-065]`, and one passed over by a skip before it was heard. Each node keeps its own history `[REQ-PD-113]`, so Rewind never reaches a passage played on another node.

## 3. The pointer

**`[SPEC-REW-030]` The Rewind pointer names a row of the Play History. It goes back to the top whenever a passage finishes or is skipped, and moves one row back on each press.**

- **At the top**, it names the newest eligible row. The player starts with the pointer at the top.
- **A departure resets it.** That means a passage that finishes, or is skipped at any point, including one left after warped listening. A departure that Rewind itself causes does not reset it, and neither does a handoff.
- **A press moves it past the row it played**, to whatever older row is eligible next.
- **It lives in memory.** A restart puts it back at the top.

**`[SPEC-REW-035]` The pointer passes over a row whose passage is sounding, is already queued, or is no longer in the catalogue.** Without this rule a passage could play twice. Suppose a passage is rewound away from after it passed the play threshold, so it already has a play row. If the rewound passage is then skipped, the pointer returns to the top, where that play row now sits, while the passage itself is waiting at the front of the queue. A passage the listener queued for themselves is passed over for the same reason.

## 4. Starting smoothly

**`[SPEC-REW-040]` The cut waits for 1.5 s of the rewound passage to be decoded, or for the whole passage if it is shorter, but never longer than 3 s.** A passage prepared as the next one is already full by the time it is needed `[REQ-AUD-160]`. A rewound passage has to be opened when the button is pressed. Until the cut, the passage being heard plays on, and natural admission into what follows it is held, so it cannot slip in ahead of the rewind. If the 3 s limit passes, the cut happens with what is ready. That is said in the log, so that a slow storage device shows up there and not as a press that did nothing.

The rewound target can fail to open. In that case it is dropped as any unopenable passage is `[REQ-PD-112]`, no cut happens, and the log says so.

**`[SPEC-REW-045]` Presses add up.** A press while an earlier one is still waiting puts its passage in front of the earlier one, and the cut plays the newest. Three quick presses replay the last three passages in their original order, followed by the one that was interrupted.

## 5. What each passage earns

**`[SPEC-REW-050]` The interrupted passage earns no skip.** It was not declined, so no rejection is written and no suppression window starts `[SPEC-PLAY-050]`. If it had already passed the play threshold, its play row stays and is finished with what was heard, as at any departure. Replaying it counts as a play again. *The maintainer, 2026-12-02:* rewound passages, whether partly or fully played, are understood to be replayed.

A passage already mixing behind the interrupted one but not yet heard, in its last ring's depth, goes back in the queue behind it. A skip drops such a passage `[REQ-AUD-162]`, but Rewind is asking to hear things again, so it drops nothing.

**`[SPEC-REW-055]` The rewound passage is the listener's own pick**, `selected_by = 'user'` `[REQ-VIS-300]`. A skip suppression it is under stays as it was. The window only stops the Director *choosing* it.

## 6. When Rew is disabled

**`[SPEC-REW-060]` Rew is disabled, and the disabled button says why, when:**

| condition | why |
| :--- | :--- |
| no eligible row is left `[SPEC-REW-035]` | nothing to go back to |
| the queue holds 100 passages or more | the maintainer's limit; it also bounds repeated presses |
| the node follows another `[SPEC-ECHO-010]` | its queue is the master's, and it would be replaced at once |
| the live backend is a guest, such as MPD `[SPEC-BK-040]` | only the local engine can stage and cut |

An echo master that rewinds needs nothing new from its followers. To them it looks like any passage started by a skip `[GDE-ECHO-337]`.

## 7. Where the control is

**`[SPEC-REW-070]` A Rew button sits leftmost among the transport buttons of every skin, in their style.** In the Lempi and MuLibPlay skins it is labelled `Rew`. In the WinAmp skin it is two left-pointing triangles, Skip's icon reversed. The snapshot carries `rewind { available, reason, next_kind, next_id }`, and the Lempi skin's Play History panel marks the row the next press will play with ⟲. The other two skins have no history panel.

The route is `POST /command/rew`, beside Skip's. It answers 202 rather than Skip's 204, because the press is only asked for there: the playback thread resolves the history row against the library, and refuses the press if Rew is disabled. The phone's Transport `Rewind` asks the same way (`host::Player::rewind`).

**`[SPEC-REW-080]` On the phones, the media session's Previous is Rew.** The session offers Previous only while Rew is available. Bluetooth, the lock screen, the notification and Android Auto share one session, so all of them get the same button `[REQ-AND-130]`. *The maintainer, 2026-12-02:* it is shown everywhere, not only to Bluetooth.

**`[SPEC-REW-085]` On the appliances, the Bluetooth Previous key is unchanged.** It still asks for the access point, or does nothing `[IMPL-BT-050]`. Rewind on a speaker is the web button's.

The framebuffer UI's 2×5 grid has no free slot, and it has no Rew.

---

**Traceability:** `[SPEC-REW-010..085]` · cites `[REQ-AND-130]`, `[REQ-AUD-140]`, `[REQ-AUD-142]`, `[REQ-AUD-158]`, `[REQ-AUD-160]`, `[REQ-AUD-162]`, `[REQ-PD-112]`, `[REQ-PD-113]`, `[REQ-VIS-250]`, `[REQ-VIS-300]` · footer added 2026-12-10 from the document's own tags
