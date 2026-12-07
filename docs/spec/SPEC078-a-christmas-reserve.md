# SPEC078: A Christmas Reserve

**Design Specification — Tier 2 · designed and built 2026-11-09, at the maintainer's direction · four faults a review found fixed 2026-11-13 · the artist gap a twelfth from 2026-11-14 · the places spread through the list, and the ramp a share from 2.5%, from 2026-12-07 · which build each node runs is [FLEET001 §3](../../fleet/FLEET001-the-fleet.md#3-what-each-runs) `[FLT-RUN-010]`, not this page · live from 1 December 06:00, not yet heard**

From 1 December to Christmas Day, a growing share of the roulette's places is kept for Christmas passages, spread evenly through the list. The share rises linearly, from 2.5% of the draw on 1 December to all of it on Christmas Day. The occasion multiplier `[SPEC-DIR-130]` is unchanged and still applies; this works on the roulette list after Stage C instead.

> **Related:** [SPEC009](SPEC009-program-director.md) `[SPEC-DIR-160]`, `[SPEC-DIR-165]` (flow and the roulette) · [SPEC037](SPEC037-eligibility-and-frequency.md) `[SPEC-DIR-111]`, `[SPEC-DIR-115]`, `[SPEC-DIR-134]` · [SPEC074](SPEC074-when-the-director-cannot-choose.md) (the relaxed draw) · [SPEC077](SPEC077-a-profanity-tolerance.md) (the same kind of per-player setting) · `player/core/src/director/christmas.rs`, `player/core/src/director/frequency.rs` (`Rotation`), `player/core/src/director/library.rs` (`roulette`, `christmas_fillers`, `load_christmas`), `player/core/src/director/shape.rs` (`too_disliked`, `last_resort`), `player/src/session.rs`, `player/src/web/control.rs`, the MuLibPlay and Lempi skins

---

## 1. Why

**`[SPEC-XMR-001]` The occasion curve alone gives little Christmas music, because rotation undoes it.** *Measured on bose, 2026-11-09:* 2,210 plays from 1 to 9 November, 41 of them Christmas recordings, at a curve of ×0.10–0.17. 38 of the 41 came in the Soft and Mellow slots. A model of Stage A calibrated on those picks put Christmas Day itself at about 9% of plays, and 24 December at about 8%, despite the curve's ×5 and ×10. Each Christmas recording, once heard, is held for 4.2 days and then takes 16.6 more to recover. Most are still recovering by late December, and six artists hold 79 of the 182 Christmas passages, each on its own rotation.

## 2. Which passages

**`[SPEC-XMR-015]` A Christmas passage is a radio passage whose recording has a Christmas value above 0.0.** The value is `user.christmas` / `christmasy`: the listener's own in `listener_characteristics` where there is one, the inherited `flavor` value where not `[SPEC-PREF-085]`. A passage takes its top recording's value `[SPEC-DIR-112]`. Only the positive class counts. Every inherited recording also carries `not_christmasy`, at 0.0 where `christmasy` is 1.0 `[SPEC-DIR-134]`, and reading the two as one value turned bose's 41 Christmas plays into 1 in a first count. The set is taken when the Director loads, from the occasion values it has just read where Christmas is a registered occasion, as it is on every node. It is read afresh only where it is not: a second pass over `flavor` cost 7.9 s cold on lempi02w. *bose, 2026-11-09:* 182 of 11,504 radio passages, 180 at 1.0, one at 0.9 and one at 0.5.

## 3. The ramp

**`[SPEC-XMR-020]` `christmas_ramp`, the share of the draw kept for Christmas, from 0.0 to 1.0, on the listener's clock at the pick's projected start `[SPEC-DIR-186]`.**

| from | to | value |
| :--- | :--- | :--- |
| 26 December 06:00 | 1 December 06:00 | 0.0: no effect at all |
| 1 December 06:00 | 25 December 06:00 | 0.025, rising linearly to 1.0 |
| 25 December 06:00 | 25 December 23:45 | 1.0 |
| 25 December 23:45 | 26 December 06:00 | falling linearly from 1.0 to 0.0 |

The local clock is the programme's own, by its stored UTC offset `[SPEC-DIR-183]`. The ramp is in code for this season, on the maintainer's word; it is not data, and no tool edits it. **A share since 2026-12-07** (the maintainer): 2.5% on 1 December, about the share Christmas had in late November with no reserve at all (3.4–4.0% of smartboardpc's plays, 25–30 November), and 100% on Christmas Day. Until then it ran from 0.0 as a count of the list's last places, which the decay turned into a much smaller share: 2.3% of the draw on 6 December, 11.5% on 13 December, 41% on 20 December.

**`[SPEC-XMR-030]` Places reserved: `christmas_ramp × size`, as one of the two whole counts either side of it, by a draw** weighted so the mean is exactly `christmas_ramp × size` (`christmas::places`). Rounded instead, 2.5 places would be 3 every time. *Size* is the roulette list's length: the flow order's 100 `[SPEC-DIR-165]`, or the whole shaped pool when there is no flow order. **With no flow order the pool is shuffled first**, so of non-Christmas passages alike in weight, the ones that give up their places are any `[SPEC-XMR-040]`. A pool with no rank was in the order its rows were read, and until 2026-11-13 the same passages, the newest imports, gave up their places in every such pick. With no decay the shuffle changes nothing else about the draw, and it is done only when places are kept.

**`[SPEC-XMR-035]` Retired 2026-12-07: the count is no longer taken against the decay.** From 2026-12-03 the reserved places were the list's last, and Stage D's 0.91 per rank `[SPEC-DIR-207]` gave them much less of the draw than the 0.96 the ramp was set at, so the count was taken again to hold the 0.96 share (`christmas::reserved_under`). Spread evenly through the list `[SPEC-XMR-040]`, *R* places hold about *R*% of the draw at any decay the player allows `[SPEC-DIR-208]`, so there is nothing to recount.

## 4. The roulette list

**`[SPEC-XMR-040]` The reserved places are spread evenly through the list** (the maintainer, 2026-12-07). Stage C ranks every passage Stage B gathered, up to about 200 `[SPEC-DIR-160]`. With *R* places reserved:

1. **Christmas already listed counts.** The Christmas passages among Stage C's first 100 count toward *R*, and all of them stay, however many there are. Each is drawn at the fillers' weight, not Stage C's.
2. **The places still short are filled by weight, then by fit.** First from the Christmas passages Stage C ranked below its first 100, heaviest first, each weighed as a filler is, with rotation cut to an hour. Then from **fillers** `[SPEC-XMR-050]`, nearest the programme first.
3. **As many others leave as were added**: the non-Christmas passages of the first 100 with the least weight (Stage A's recovery × preference, before any decay), and of two alike, the lower in Stage C's order.
4. **Each half in flow order, then interleaved.** The Christmas passages are sorted by Stage C's own measure `[SPEC-FDR-040]`; the others keep Stage C's order. Of a list *n* long holding *c* Christmas passages, the *i*th stands at ⌊(*i* + ½)·*n* / *c*⌋, the centre of the *i*th of *c* equal stretches: every other place at 50 of 100, one in four at 25.

**Centred, not first in each stretch.** At 0.91 per rank one Christmas passage at the top of the list holds 9% of the draw, at the centre 0.1%; five placed first hold 10.6%, five centred 4.1%. Centred, *c* places of 100 hold within three points of *c*% of the draw at equal weights, from a handful up. Each pick's share also follows the weights: a filler heard yesterday weighs about ×0.06 `[SPEC-XMR-050]`. **Weight chooses, flow orders:** ordering either half by weight would let weight count twice, as weight × decay by weight rank, and would lose the continuity Stage C exists for `[SPEC-DIR-180]`. **Christmas listed by flow alone is spread out too:** after a Christmas song, Stage C may list several at the top; they now hold their share, not the top of the draw.

**Every Christmas passage in the list is on one scale**, the fillers' `[SPEC-XMR-050]`, whether Stage C listed it, it moved up, or it is a filler (the maintainer, 2026-12-07). For a few hours that day one already listed kept Stage C's weight: heard six days ago, ×0.11 there against ×0.36 as a filler. Until 2026-11-13 one moved up kept Stage C's weight, its recovery running from the end of its rotation, while a filler's ran from its last play. A passage heard five days ago then weighed ×0.05 against ×0.06 for one heard yesterday. The reserve favoured what had played most recently, and a passage lost weight on leaving its rotation. Cutting rotation short never makes a passage lighter, and both weighings rise with the time since the last play (`frequency.rs`, tested on a grid of ages).

Stage D draws on the list as ever: weight × decay^rank `[SPEC-DIR-165]`. From 2026-11-09 to 2026-12-07 the reserved places were the list's last, the roulette's lowest ranks, so the effect was **deliberately non-linear**: at 0.96 per rank they held about 3% of the draw at *R* = 25, 11% at 50, 35% at 75 and 85% at 96. The maintainer replaced that with a linear share.

**`[SPEC-XMR-042]` These shares are targets for the full catalogue, as the hub holds it, and for no smaller one** (the maintainer, 2026-11-14). *R* is always counted against the flow order's 100. Where Stage B gathers fewer than 100 -- a phone, a new node, a slot whose seeds sit close together -- every passage Stage C ranked stays, and the Christmas passages added make the list longer, up to 100, rather than displace any. Christmas then holds more of the draw than *R*% of a full list would give it. A review on 2026-11-14 worked one such pick under the last-places rule: 30 passages on 3 December at *R* = 8 gave the fillers about 10% of the draw, against 0.7% in a full list. That is accepted. Such a pick still chooses a reasonable passage, and in December a small library is held to no particular Christmas share. `a_short_pool_reserves_no_more_than_asked` tests how many places a short list reserves, not what share of the draw they take.

**`[SPEC-XMR-045]` A pool of passages without flavor keeps no places.** When nothing with flavor is left to choose, Stage B's pool is its last resort `[SPEC-DIR-147]`. A Christmas passage with flavor beside those would be drawn where `[SPEC-DIR-147]` says none may be, and there is nothing to place Christmas by. So that pick reserves nothing (the maintainer, 2026-11-13). Stage B says it took the last resort (`last_resort` in its record), and the reserve reads that. The pick's tally carries `last_resort` when places were due, and the skins say *no places kept for Christmas: nothing in the pool has flavor to place them by*.

**`[SPEC-XMR-050]` A filler is a Christmas passage from outside Stage C's list, nearest the programme first, with rotation cut to an hour.**
- **Which:** Christmas passages not already in the list or queued, ordered by distance to the nearest seed of the slot on air, as Stage B measures it. With no seeds, they are ordered by flow distance from the queue tail, as Stage C ranks. One without flavor is never a filler: the reserve keeps places only in a pool with flavor `[SPEC-XMR-045]`. Until 2026-11-13 such a passage was sorted last, which with no seeds was no order at all. One too close to Dislike-Taste is left out where Stage B would leave it out, by Stage B's own test (`shape::too_disliked`). That test reads the Dislike only when the slot has seeds `[SPEC-DIR-222]`.
- **Cut to an hour:** every rotation block, whether recording, work or related, holds for **an hour at most**, after the recording time scale. A rotation already shorter keeps its own length (the maintainer, 2026-12-03). Until then these blocks were set aside entirely, and a short filler was heard again as soon as 26 minutes after it played `[SPEC-XMR-910]`.
- **The artist:** its rotation is set aside all but **a twelfth of it**. An artist is still held out for a twelfth of its own rotation, after the artist time scale: 50 min on the 10-hour default, 2 h 10 min for an artist held 26 hours (the maintainer, 2026-11-14). From 2026-11-13 it was a sixth: 1 h 40 min and 4 h 20 min. Without the gap, a filler by the artist on air could follow it at once. On Christmas Day the ×10 curve lifts an artist heard four minutes ago to ×0.067, over the floor, and six artists hold 79 of the 182 Christmas passages. The gap is a block only.
- **The artist's recovery: an hour from its last play**, after the artist time scale, or its own recovery where that is shorter (the maintainer, 2026-12-07). Past its gap, an artist heard more than an hour ago costs a Christmas passage nothing; at 55 minutes it weighs 55/60. Until then the artist's whole recovery ran from the last play, so a Christmas song by an artist heard three hours earlier still weighed a fraction.
- **Kept:** every recording, work and related recovery, measured from the end of the hour rather than from the end of the rotation: a recording heard a day ago weighs 23 hours ÷ 16.6 days of recovery, about ×0.06, where its rotation would have held it out. Every Christmas passage in the list is weighed the same way `[SPEC-XMR-040]`.
- **Still applied:** a hold, the length filters, the profanity tolerance, the skip and dequeue windows, restraint, the occasion multiplier and the 0.001 floor. A recording just played therefore weighs nothing and stays out.
- Fillers are weighed only when moving up leaves places empty.

**`[SPEC-XMR-060]` A shortage of Christmas leaves the list full.** Christmas already listed, moving up and fillers together count toward *R*. A place they cannot fill stays with the non-Christmas passage that held it, so the roulette still draws on 100 wherever the shaped pool allows. Until 2026-12-07 such a place was **backfilled** from below the cutoff.

**`[SPEC-XMR-070]` Said in "why this passage?".** Each pick records its `place`: `flow` (one of Stage C's first 100, Christmas or not), `moved_up` or `filler`; `backfill` is in records from before 2026-12-07 only. It also records the reserve's `christmas` tally: whether it is enabled, the ramp, whether the list had a flow order (`ranked`), places reserved, how many Christmas passages were already `listed`, how many were moved up and filled, how many reserved places stayed with others (`backfilled`), and `last_resort` `[SPEC-XMR-045]`. The skins add a clause to the why line. A filler and a passage moved up say their rotation was cut to an hour. Both are in the stored decision `[SPEC-DIR-190]`.

**With no flow order the clause counts Christmas passages, not places.** *R* is then counted against the whole shaped pool `[SPEC-XMR-030]`, about 8,250 places on 19 December over an 11,000-passage pool, where the library holds a few hundred Christmas passages. A backfilled place there holds one of Stage C's own passages, which sits no lower in any order. Until 2026-11-14 the clause said *from a Christmas place no Christmas passage could fill (8250 of the places kept for Christmas)* for most such picks. It now says how many Christmas passages were given places. A record stored before `ranked` existed reads as before.

## 5. The switch

**`[SPEC-XMR-080]` On by default, a person's to turn off, and kept on the player.** Each player has its own setting, `christmas_reserve` in its `player_settings`, written `on` or `off`. An absent or unreadable value is on. It is never shared, as the profanity tolerance is not `[SPEC-PTL-030]`. `POST /director/christmas/:on` sets it, and it is live from the next pick. The snapshot carries `christmas_reserve` and `christmas_ramp`, the ramp now. Its readout is the ramp as a percentage in season, *on* out of season, and *off*. Where it is shown (the maintainer, 2026-11-09):
- **Lempi skin:** a checkbox on the Settings page, always. A follower plays what its leader chose `[SPEC-ECHO-010]`, so while this node follows, the switch stays usable and a note under it says it has no effect while following.
- **MuLibPlay skin:** a checkbox under the profanity slider, shown only while the ramp is above 0.0, and never while this node follows.
- **WinAmp skin:** none.

**`[SPEC-XMR-090]` Where it does not reach.**
- **People:** a passage queued by hand, an album played whole and a search are untouched `[GDE-OCP-900]`.
- **The relaxed draw** `[SPEC-DIR-232]` keeps no reserve: it is the answer to rotation having emptied the pool, and it already sets rotation aside for every passage alike.
- **The pre-Director fill** `Library::fallback_radio` has no Stage C, so it has no reserve either.

## 6. What it does on bose

**`[SPEC-XMR-100]` The real Director, run forward.** `seasonsim` loads a Director from a copy of a node's pair, opened read-only, and picks from now to the end of December. Until 2026-11-13 it read the player's settings through a store that opens read-write and makes its tables on an older listener, so a run could change the copy it measured. Each pick is made at its start, settled as a play, and followed by the next at its end, with the last *queue depth* picks kept out. It runs once with the reserve off and once with it on. A run that finds nothing to choose stops there. Each day is the mean of the runs that reached it: a `runs` column says how many did, and a line under the table names each run that stopped and when. Before 2026-11-14 the table said neither. Nothing is skipped, and every passage plays whole and back to back, so it makes about 335 picks a day where bose made 263. *Run 2026-11-13 on bose's pair as read that night, 195 Christmas passages of 12,085, seed 1, one season each way. The build before the fixes of 2026-11-13 (`65abce9`) and the build with them ran on the same copy:*

| day | reserve off | on, before the fixes | on, with the fixes |
| :--- | ---: | ---: | ---: |
| 5 December | 2.9% | 6.6% | 5.7% |
| 13 December | 3.0% | 14.5% | 18% |
| 20 December | 3.2% | 34% | 36% |
| 24 December | 4.3% | 70%: 165 passages, the most-played 4 times | 71%: 156, the most-played 5 times |
| 25 December | 3.8% | 97%: 173 passages, the most-played 6 times | 92%: 165, the most-played 6 times |
| 27–29 December | 1.2–2.1% | 0%: every Christmas passage still recovering | 0% |
| December | 2.9% | 20.6% | 21.6% |

**With the reserve off the two builds agree**, in every day's count: 306 Christmas plays of 10,442 picks. Nothing the fixes change reaches a pick with no places kept. With it on, December moves by a point. Christmas Day falls from 97% to 92%: the artist gap holds out fillers by an artist heard within a sixth of its rotation, and their places are backfilled. These runs used the sixth. The twelfth of 2026-11-14 `[SPEC-XMR-050]` has not been run. It holds out fewer fillers, so Christmas Day is expected between the two columns, but that is not measured. One season's daily figures vary by a few points, and the other days' differences are within that. Almost every Christmas play with the reserve on was a filler: Stage C's own list rarely holds a Christmas passage that is eligible. A median pick took 12.8 ms with the fixes and 12.9 ms without, the two runs side by side on the desktop.

The first run, 2026-11-09 on that day's pair, found 20.4% of December with the reserve on. The model of the first estimate was a Monte Carlo of Stage A in Python, calibrated per slot on bose's picks of 1–9 November. It came within a few points of the real Director with the reserve on, and overstated the share with it off.

**The places spread through the list, against the last places** `[SPEC-XMR-040]`. *Run 2026-12-07 on bose's listener as read at 10:30 that day, with the hub's catalogue of 2026-12-01: 332 Christmas passages of 12,989, three seeds, 7 to 25 December. Share of picks, mean of the three:*

| | 8 Dec | 10 Dec | 13 Dec | 16 Dec | 20 Dec | 22 Dec | 24 Dec | 25 Dec | 7–25 Dec |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| target, the ramp | 34% | 42% | 54% | 66% | 83% | 91% | 99% | 100% | |
| every Christmas passage on one scale, the artist an hour (later that day) | 28.6% | 30.5% | 41.6% | 48.4% | 55.8% | 65.8% | 86.6% | 99.6% | 52.0% |
| spread through the list | 18.6% | 21.7% | 30.3% | 35.2% | 40.9% | 54.3% | 77.1% | 99.3% | 41.9% |
| the last places (`18ca69c`) | 11.5% | 12.5% | 17.6% | 24.4% | 34.2% | 49.4% | 76.1% | 98.6% | 33.6% |
| no reserve | 1.4% | 1.9% | 1.7% | 3.0% | 3.9% | 4.3% | 4.8% | 5.5% | 3.1% |

**Plays fall short of the share of places.** The places hold the ramp's share of the draw only at equal weights, and Christmas passages are not equal: played far more often in December, most are recovering, weighed with rotation cut to an hour `[SPEC-XMR-050]`, against others mostly recovered. Spread through the list gives more Christmas than the last places every day until the last three, when both reach nearly every place. Most different Christmas passages a day: 228 on Christmas Day either way; the most-played one 8.7 times that day, against 10.3. A median pick took 16.9 ms, against 17.2. **Weighing every Christmas passage in the list on the fillers' scale, with the artist's recovery an hour** (the maintainer, 2026-12-07), closes about half the gap to the ramp on most days, and gives 52.0% of 7–25 December: 228 and 230 different Christmas passages on Christmas Day, the most-played one 10.0 times, median pick 13.8 ms. A day of the desktop's own pair (8 December, three seeds each way) went from 21.5–25.2% to 32.3–37.1%, by distance and by direction alike.

## 7. Open

**`[SPEC-XMR-900]` Not yet heard.** It goes live at 1 December 06:00 on every node that runs it, and which build each node runs is FLEET001's to say `[FLT-RUN-010]`. Until 2026-11-13 this line said the reserve was on the desktop only, a week after every node had it: a second record of a deploy goes stale, which is why there is only one. The fixes of 2026-11-13, and the twelfth and the record's `ranked` of 2026-11-14, need every node running them before 1 December too. More `seasonsim` runs would narrow the daily figures, which vary by a few points from day to day.

**`[SPEC-XMR-910]` Christmas Day repeats.** With rotation set aside, the most-played Christmas passages play six times on 25 December, about every three hours of the day, both before the fixes of 2026-11-13 and after them `[SPEC-XMR-100]`. The first run had seven. The artist gap keeps an artist apart from itself, not a passage, and nothing limited a passage's own repeats. A minimum gap was offered and not asked for, until a simulated year showed how short the gap could be: 12 Christmas songs heard again within the hour in December, the same filler each time and seven of them on Christmas Day, Vince Guaraldi's *Hark, the Herald Angels Sing* (1:52) at 07:01, 07:28 and 07:54 (run 6 of `data/sim/results.db`, 2026-12-03). Since then every rotation block holds a filler for up to an hour `[SPEC-XMR-050]`. Over December on the same pair that left none within the hour and 12 within two, where there had been 40, with Christmas plays 2,313 against 2,343 and Christmas Day at 97.8% against 98.3%. Within the hour was also none at a rank decay of 0.90, and under SPEC085's direction score.

---

**Traceability:** `[SPEC-XMR-001..100]`, `[SPEC-XMR-900]`, `[SPEC-XMR-910]` · from the maintainer's design of 2026-11-09, and decisions of 2026-11-13 on a review's findings `[SPEC-XMR-040]`, `[SPEC-XMR-045]`, `[SPEC-XMR-050]`, and of 2026-11-14 on another's `[SPEC-XMR-042]`, `[SPEC-XMR-050]`, `[SPEC-XMR-070]`, and the maintainer's redesign of 2026-12-07 `[SPEC-XMR-020]`, `[SPEC-XMR-030]`, `[SPEC-XMR-040]` · satisfies `[REQ-PD-129]` · builds on `[SPEC-DIR-147]`, `[SPEC-DIR-160]`, `[SPEC-DIR-165]`, `[SPEC-DIR-186]`, `[SPEC-DIR-222]`, `[SPEC-PTL-030]`
