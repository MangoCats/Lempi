# SPEC009: Program Director

**Design Specification — Tier 2 · re-read against the code and restructured 2026-11-01**

How Lempi chooses the next passage. Reproduces MuLibPlay's six-years-proven selection algorithm `[GDE-PD-010..050]`, extended with the full flavor vector — AcousticBrainz's 18 characteristics, 71 dimensions `[ENT-CHAR-010]`, beside the listener's own, which take part too `[SPEC-FD-112]` — and with Like-Taste, which is built but has never had data.

> **Related:** [REQ002 §2](REQ002-functional-requirements.md#2-program-director--pd) · [SPEC037](SPEC037-eligibility-and-frequency.md) for Stage A · [SPEC074](SPEC074-when-the-director-cannot-choose.md) for startup and the two fallbacks · [SPEC005](SPEC005-flavor-distance.md) for flavor distance · [SPEC062](SPEC062-named-programmes.md) for programmes as named things · [SPEC023](SPEC023-domain-vocabulary.md) for the words — rotation, weighting and flavor score **recordings** (occasionally passages, where noted), and the panel showing this is "Why this passage?" `[REQ-VIS-100]` · inherited [MCR-SPEC005](../inherited/mcrhythm/MCR-SPEC005-program_director.md), [MCR-SPEC006](../inherited/mcrhythm/MCR-SPEC006-like_dislike.md)

---

## 1. The Governing Idea

**`[SPEC-DIR-100]` Two orthogonal mechanisms, kept orthogonal.** This is why MuLibPlay works, and the single most important thing not to break:

| Mechanism | Answers | Inputs |
| :--- | :--- | :--- |
| **Frequency** | *How often may this play?* | rotation, recovery, restraint, play history, occasion |
| **Character** | *Does this fit right now?* | the slot's seeds, Taste, flavor distance |

They never mix. Frequency produces a weight; character shapes and orders a pool. Conflating them was rejected explicitly `[GDE-OPN-030]`: a taste-match factor folded into the weight would make "I like this" and "play this often" indistinguishable, and the weight undecomposable for `[REQ-VIS-100]`.

**`[SPEC-DIR-105]` Randomness is applied last**, over an already-shaped pool `[GDE-PD-050]`. Character comes from the shaping; surprise comes from the roulette.

---

## 2. Every Path a Pick Can Take

**`[SPEC-DIR-107]`** The engine asks for a pick whenever its queue is shorter than its depth (five by default), one pick at a time, each marked as coming before the next is asked for `[SPEC-DIR-115]`. **Everything in the queue is kept out of the next pick**, whether the listener put it there or the Director did — and so is what has already left the queue for the output: the passage on air, and one fading in over it (`sounding_ids`). Rotation holds those out of an ordinary pick anyway; the two fallbacks set rotation aside, and without this could queue the passage now playing to play straight after itself. `mpd_direct` asks the same Director the same way, with MPD's queue as the queue `[SPEC015]`: every entry in it, added through any client, is resolved to its passage (by Id, URI or sticker) and kept out. A Director rebuilt while the player runs is told, when it lands, what is queued and on air and what was played or declined while it was built: the build reads the history once, early, and a skip after that read would otherwise be offered again at once `[REQ-PD-112]`.

**`[SPEC-DIR-109]` `mpd_direct` is the player's own `Session` over the player's own MPD backend, following what the player changes while it runs.** *(Rebuilt thin 2026-11-01, at the maintainer's direction: its own copy of the refill loop had drifted — a skip kept its queueing mark, a hand-added song never reached rotation, and no mark was ever resolved.)* It is another process on the same listener file, so the session is a **follower** (`Role::Follower`): every 5 s it reads the file for what the player's in-process controls would have told it — a programme edit (its slots and seeds, compared as one string), the slot held by hand, the stored UTC offset `[SPEC-DIR-183]`, the suppression windows `[SPEC-PLAY-050]`, and a Director rebuild the player started (`player_settings.director_rebuilt_at`, stamped at every rebuild but the first build at start) — and takes each through the same cells, so a rebuild is built on its own thread and swapped in exactly as the player's is. It leaves alone what the player keeps there: it never writes the remembered queue, which is the player's and not MPD's, nor the rebuild stamp it follows. Without `--write` it records nothing it chooses or hears — no play, rejection, decision or offset — and keeps in memory what it heard, so a Director rebuilt while it runs is told; with it, it records as the player does and asks the OS for the offset hourly, never past a hand-set hold. `mpd_session` is a follower too.

```
 player start ─ Session::prime ................................. SPEC074 §1
   1. the resume point            2. the remembered queue
   3. a refill, for whatever is still short
         │
 refill ─┴─ (every tick, while the queue is short)
   │
   ├─ no Director yet ─▶ Library::fallback_radio ................ SPEC074 §2
   │                     every rule but rotation, default tuning,
   │                     no programme, no flavor; a batch at once
   │
   └─ Director::decide(skip = what is queued,
   │                   after = the queue's tail, else the passage on air,
   │                   starts_at = when the pick will begin) ...... §6
   │     A. eligibility & frequency .. weight per radio passage .. SPEC037
   │     B. pool shaping .............. seeds of the slot then,
   │                                    Like-Taste, Dislike ...... §4
   │     C. flow ...................... sort by distance to `after`,
   │                                    when `after` has flavor .. §5
   │     D. roulette .................. top 100 × 0.91^rank, drawn;
   │                                    with no flow, all, undecayed
   │     ─▶ picked: mark as coming, record, enqueue ............. §7
   │
   └─ nothing eligible ─▶ Director::decide_relaxed .............. SPEC074 §3
                         A without rotation or recovery, B as above,
                         no C, the longest idle favoured
                         ─▶ still nothing: queue nothing, rest 30 s
```

---

## 3. Stage A — Eligibility and Frequency

Its own document: [SPEC037](SPEC037-eligibility-and-frequency.md). Stage A reads no flavor, seed or Taste; it decides which radio passages may play now and how heavily each is weighted.

---

## 4. Stage B — Pool Shaping

**`[SPEC-DIR-140]` Seeds define the target.** The slot a pick is for `[SPEC-DIR-186]` names its seeds, recordings that exemplify its sound `[ENT-SEED-010]` — MuLibPlay's were 6–8 per slot `[GDE-PD-040]`, though nothing enforces a count. At most `max_seeds` are used: one per artist, counting every credit of each seed, the least-recently-played first. Naming songs beats tuning sliders, and it is the mechanism MuLibPlay users actually exercised.

**`[SPEC-DIR-142]` A seed without flavor shapes nothing, and is passed over.** A seed works only through its flavor. One with none is skipped **before** the cap, so it never takes a place a seed with flavor could fill; it is named once in the log when the Director is built, and flagged on the player's Programme page and the hub's Programmes page. "Has flavor" is any `flavor` row for the recording. Measured 2026-11-01: none of the hub's 49 seeds lacks flavor.

**`[SPEC-DIR-145]` Prune, then gather** — both over flavor distance `[SPEC-FD-040]`, where a passage's distance to the programme is its distance to the **nearest** seed:

1. **Prune** — when more than `excl_pool` are eligible, keep the `excl_pool` nearest.
2. **Gather** — take the `rand_pool × 2 / seeds` nearest to *each* seed, and union them.

Gathering is per seed, not a global top-N, so one seed in a dense region cannot supply the whole pool and silently drop the rest of the programme slot.

**`[SPEC-DIR-147]` A passage without flavor is an unknown quantity, chosen only as a last resort** (the maintainer, 2026-11-01). The player must still play something when too few passages with flavor are available. It must not represent passages without flavor in proportion: one would be chosen only if and when nothing remains but passages with flavor that are known to be wrong or unwanted. Measured 2026-11-01: **37 of 10,850** radio passages on the hub have no flavor, all of them identified recordings flavor was never extracted for. Every tags-only passage on a phone is in this class too `[REQ-AND-310]`.

**As built, 2026-11-01, on every path.** "Has flavor" is any `flavor` row for the passage's top recording `[SPEC-DIR-112]`. Stage B (`shape`) takes the passages with flavor and passes over the rest whenever one with flavor is left — after Stage A, the skip list and the Dislike filter — with seeds or without; the record counts them as `unmeasured_out`. So a passage without flavor is drawn only when every eligible one with flavor is queued, blocked or disliked, and then the draw is among the passages without, by weight, with no flow order (they have no distance to rank by). It comes before a disliked passage, never before a neutral one. `decide_relaxed` shapes through the same function, so the rule holds with rotation set aside; `fallback_radio`, with no Director, draws every eligible passage with flavor before any without.

A tags-only phone `[REQ-AND-310]` is all last resort, and plays as a library with no flavor always did: by weight.

**`[SPEC-DIR-150]` Taste enters here, and only here** `[GDE-OPN-030]`. Like-Taste and Dislike-Taste are weighted centroids of the flavor of liked and disliked recordings `[MTA-SMPL-020]`, built once per Director from `listener_likes` — **one per library, not per listener**. Who is listening is not modelled at all; per-listener Taste is one of several possible future directions `[SPEC-DIR-220]`.

- **Like-Taste is an additional seed.** A slot's seeds weigh 1.0, and Like-Taste weighs `like_seed_weight` (1.0 today). In `shape`, a candidate's distance to a seed is divided by that seed's weight, and the divided figure is used in exactly two places:
  1. **Pruning** ranks candidates by their divided distance to the *nearest* seed. Here the weight acts: above 1.0 a passage near Like-Taste survives the cut over one equally near a slot seed, below 1.0 the reverse.
  2. **Gathering** ranks candidates for each seed by their divided distance to *that* seed. Every candidate is divided by the same number, so the order is the order of the raw distances, and each seed — Like-Taste included — takes the same `rand_pool × 2 / seeds`. The weight changes nothing here.

  Nothing else sees it: flow (Stage C) measures from the queue tail, the roulette draws on Stage-A weights, and the record's `seed_distances` are the raw distances. At today's 1.0 it has no effect at all; whatever its value, it never changes Like-Taste's share of the gathered pool, a weight, or the flow order.
- **Dislike-Taste is mostly unimplemented**, and one of several possible future directions. What exists is an exclusion filter: passages within `dislike_radius` of it leave the pool before pruning, the use McRhythm suggested `[LD-LIKE-021]`. It runs only when there are seeds; with none, Stage B is bypassed and a Dislike does nothing. **A Dislike never empties the pool**: where every passage with flavor is disliked, one without flavor is the last resort `[SPEC-DIR-147]`, and with none of those either the Dislike is set aside for that pick (`dislike_set_aside` in the record) — the pick is not sent to the relaxed fallback, which would set rotation aside instead `[SPEC-DIR-155]`.

> **Neither half has ever had data.** Nothing in Lempi writes `listener_likes` — it is empty on the hub (read 2026-11-01) — so both centroids are tested and unexercised, and `dislike_radius` and `like_seed_weight` are **new and unvalidated** `[SPEC-DIR-195]`.

**`[SPEC-DIR-155]` Taste never blocks and never boosts frequency.** A disliked passage leaves the *pool*; its rotation and restraint are unchanged, and removing the Dislike returns behaviour to baseline with no residue.

**`[SPEC-DIR-157]` Shaping is visible in what plays.** *(Built 2026-08-10.)* The same library at three times of day, six passages each:

| Slot | Queue | Mean length |
| :--- | :--- | ---: |
| **Prog** 19:00 | Steely Dan *Aja*, Traffic, Rush *Jacob's Ladder*, Led Zeppelin, Genesis *Squonk* | ~440 s |
| **Groove** 15:00 | Genesis *Los Endos*, Fatboy Slim, U2, Paula Abdul (dance mix), Massive Attack | ~270 s |
| **Light** 10:00 | Genesis *Invisible Touch*, Beatles *Lovely Rita*, Tom Petty, Heart | ~200 s |

Genesis appears in all three, and a *different* Genesis each time. That is the property the metric exists for: similarity by sound rather than by artist. Length was never an input to shaping; it separates because prog is long and pop is short.

**`[SPEC-DIR-158]` Cold start: weighted by length and season, ordered by flow, not uniform.** With no history, no Likes, no tuning and no seeds, what actually happens:

- **Stage A** blocks nothing by rotation and ramps nothing — no passage has played — and every restraint is `10^0 = 1.0`. Each weight is then the **length bonus** (×2 at 45 s and under, ×1 at 180 s, ×0.22 at an hour `[SPEC-DIR-125]`) times the **occasion multiplier**, so the children's passages and out-of-season ones still fall below `min_weight` and are out `[SPEC-DIR-136]`. The filters, holds and failed files apply as always.
- **Stage B** has no seeds and passes every eligible passage with flavor through `[SPEC-DIR-147]`.
- **Stages C and D**: the first pick of a fresh start has nothing to follow, so it is drawn from every eligible passage by that weight. Every later pick follows the one before: the pool is sorted by flavor distance to it, the nearest 100 decayed by rank, and drawn — so the station drifts by sound from wherever it began.
- Each pick then blocks its recording, works and artists by rotation, as at any other time.

A slot with seeds is the minimum for a station with a character of its own.

---

## 5. Stages C & D — Flow and Roulette

**`[SPEC-DIR-160]` Flow.** Re-sort the pool by flavor distance to the passage this pick will follow: the last passage already queued, or, with nothing queued, the passage on air. Consecutive passages then blend `[GDE-PD-050]`, and that continuity is what makes a hard slot switch acceptable `[SPEC-DIR-180]`. With no such passage, or one without flavor, or a pool with nothing that can be measured from it, there is no flow order. A passage in a flow order that cannot itself be measured from the tail sorts after every one that can, in no order among them — not the order the rows were read in, which the cut to the top 100 would turn into the same few every time.

> **Future direction `[SPEC-FD-170]`:** flow matches whole-passage flavor to whole-passage flavor, but a handover is heard as the *end* of one passage against the *start* of the next. Matching `exit → entry` would model the transition rather than the pairing. Not the current target — it roughly triples extraction cost.

**`[SPEC-DIR-165]` Roulette.** With a flow order: take the top `rand_pool` (100), apply rank decay `w × decay^rank`, and draw by the decayed weights. **With no flow order there is no meaningful rank**, so the draw is over the whole shaped pool at undecayed weight, and the record says so: with seeds, up to 200 gathered; with none, every eligible passage with flavor. Either way the draw is by weight, not by rank: a lower-ranked passage can win, which is where the surprise lives. From 1 December to Christmas Day a growing share of that list's places is kept for Christmas passages, spread evenly through it `[SPEC-XMR-040]`.

**`[SPEC-DIR-167]` Both measurable.** *(Built 2026-08-10.)* Across eight consecutive picks, mean distance between a passage and the one it followed was **0.432**, against a library median of 1.052 `[SPEC-FD-085]` — **59% closer than random pairs**. Winning ranks: **5, 10, 17, 24, 31, 50, 61, 99** — one from rank 99 at a weight of 0.006. A director that always returned rank 0 would be a bug, not good taste.

---

## 6. The Programme and Its Slots

**`[SPEC-DIR-180]` One slot is on air at a time, and the switch is hard.** A node runs one **programme**, the whole day `[ENT-PROGRAMME-010]`, made of **programme slots** `[ENT-SLOT-010]`, each a name, a start time and its seeds. Every slot has a start time; one without is refused wherever a programme is made or received `[ENT-SLOT-010]`. A slot has no stored end: it runs from its start until the next slot's start, wrapping through midnight, so the slots cover the day with no gap and no overlap. The slot on air is whichever started most recently. MuLibPlay's day had eight slots `[GDE-PD-040]`; Lempi takes any number. Blending neighbours was rejected: six years of production show no complaint, flow already smooths the change `[SPEC-DIR-160]`, and blending adds a tunable nobody asked for while making "which slot am I in?" ambiguous.

**`[SPEC-DIR-182]` Everything on the clock is local time.** Slot start times and the occasion calendar `[SPEC-DIR-132]` both read the listener's wall clock, through `listener_settings.utc_offset_minutes`. The player syncs it from the OS at start and hourly — unless a person holds it by hand `[SPEC-DIR-183]` — since the column's default is UTC and most listeners are not `[REQ-VIS-255]`. Seasons read local time since 2026-11-01; before, they turned at UTC midnight.

**`[SPEC-DIR-183]` The offset can be seen, set by hand, and resynced.** *(Built 2026-11-01, at the maintainer's direction.)* The Lempi skin's Settings page shows *Clock offset from UTC* as ±HH:MM, and whether it came from the OS or was set by hand. Typing one (`POST /clock/utc-offset/:minutes`, at most 18 hours either way) stores it and **holds it**: the hourly resync and the one at start then leave it alone and return it as stored, or a hand edit would be undone within the hour. *Resync from OS* (`POST /clock/utc-offset/os`) releases the hold and takes the OS's offset at once. The hold is `utc_offset_by_hand` in `player_settings`, beside the held slot; the engine applies either request on its next refill, to the store and the running Director together, and the snapshot's `utc_offset` says what took.

**`[SPEC-DIR-185]` A slot held by hand overrides the clock** until the listener reverts. `POST /programme/slot/:id` holds slot `id`; the literal `auto` releases it, and the pickers offer that as "Automatic (by time of day)" `[REQ-VIS-255]`. `POST /program/:id` is the same route under its older name `[SPEC-VOC-020]`. The hold is persisted (`PlayerStore::save_manual_slot`) and restored at start; `auto` deletes it, so "never chosen" and "released" read back alike. A held slot that an edit removes is released; one an edit renews with new seeds keeps its hold under its new id `[SPEC-PGM-125]`. A save refreshes the list the route checks at once, so a slot just saved can be held straight away, rather than being refused until the engine's next refill rebuilds the list from its Director. Motivated by `lempiplay3` `[SPEC036]`, a vehicle with no realtime clock, whose buttons never send `auto`.

**`[SPEC-DIR-186]` Every judgement in a pick is made as of when it will start**, not when it is chosen (the maintainer, 2026-11-01: the slot first, then rotation, the rejection windows and the season with it). Its start is projected: now, plus what is left of the passage on air and of every passage queued ahead of it, played through without a skip (`Playback::ahead_ms`), plus each pick made before it in the same refill. A pick queued at 21:50 behind fifteen minutes of music is the 22:00 slot's, and its seeds shape it; an artist whose rotation ends at 22:00 may be it, a skip whose window ends then no longer holds it out, and a pick queued at 23:50 to play at 00:05 is weighed on the next day's season. A paused player projects as though it were playing now. The record carries the projection as `starts_at` `[SPEC-DIR-190]`, and every term in it was judged then. So that the next pick measures this one rightly, **a pick is marked as coming as of its own start**, and so is each passage queued when a Director lands after a rebuild, and a person's pick, by where it stands in the queue; the passage on air is marked as of now. The no-Director fallback judges its whole batch as of the first one's start. The pool the pages show is counted as of now. Not counted: the overlap of a crossfade, a loop held by hand, and in MPD a song a person queued that the library cannot name. A slot held by hand `[SPEC-DIR-185]` is held at every start.

---

## 7. Visibility Contract

**`[SPEC-DIR-190]`** Every pick the player's Director makes writes a `selection_decisions` record `[SPEC-SC-100]` sufficient to reconstruct it `[REQ-VIS-100]`: the Stage-A terms (artist weight, recording restraint and ramp, related damping, length bonus, occasion), the final weight, the shaping counts, the distance to each seed, the flow distance, the rank, the decayed weight, the roulette target, the slot the pick was chosen for by name and by id — the id also in the row's own `program_id`, since 2026-11-01 — and when it was projected to start (`starts_at`) `[SPEC-DIR-186]`, **and the five heaviest runners-up, by decayed weight**. A slot whose seeds change takes a new id `[SPEC-PGM-125]`, so `program_id` names the seeds a pick was shaped by. The no-Director fallback writes none `[SPEC-DIR-230]`. On MPD the same record is also published as the sticker `lempi.why` `[SPEC-MPD-050]`, and `mpd_direct` writes the row only with `--write` `[SPEC-DIR-109]`.

**`[SPEC-DIR-191]` The stated chance is the chance it had.** `share_pct` is the weight the passage was drawn on over the total drawn on: decayed over decayed with a flow order, undecayed over undecayed without. *Corrected 2026-11-01*: it had divided the undecayed weight by the decayed total, overstating every pick below rank 0 — some 8-fold at rank 50 and 57-fold at rank 99.

**`[SPEC-DIR-192]` What the record does not break out.** The artist weight is one figure for every credited artist together `[SPEC-DIR-114]`, not which credit set the ramp. The occasion multiplier is the combined scalar, not the curve and value behind it. Like-Taste's distance sits among the seed distances, unlabelled. Each is a recordable extension of `Weighing`/`Explanation`, not yet built.

The orthogonality of `[SPEC-DIR-100]` is what makes this legible: the panel tells *how often* and *does it fit* as two stories rather than one opaque product.

---

## 8. Parameters

**`[SPEC-DIR-195]`** Provenance matters — some values are proven, some re-verified here, some new:

| Parameter | Value | Status |
| :--- | ---: | :--- |
| `min_weight` | 0.001 | Proven |
| `max_seeds` | 5 | Proven |
| min / max length, max depth | 30 s / 3600 s / 10800 s | Proven |
| length bonus midpoint, cap | 180 s, 4.0 | Proven — see `[SPEC-DIR-125]` for what it favours |
| `excl_pool` | 1000 | **Re-verified** `[SPEC-DIR-205]` |
| `rand_pool` | 100 | **Re-verified** |
| rank `decay` | 0.91, a player's own from 0.85 to 0.98 | **Changed 2026-12-03** `[SPEC-DIR-207]`, `[SPEC-DIR-208]` |
| `dislike_radius`, `like_seed_weight` | 0.5, 1.0 | **New, unvalidated** |

**`[SPEC-DIR-200]` Why they were questioned.** The pool parameters were tuned on 8,116 passages over 11 unweighted characteristics. Lempi measures distance over 18 characteristics with scale normalisation and reliability weighting `[SPEC-FD-040]`, and between-recording spread varies 3× across them `[SPEC-FD-050]`. Carrying 1000/100/0.96 across unchanged was an assumption, so they were re-derived — below.

**`[SPEC-DIR-205]` Re-derived 2026-08-13, and kept.** Measured by `tools/pool_params.py`, comparing where each pool boundary falls in distance under both metrics:

| | rank 10 | rank 200 (*gather*) | rank 1000 (*excl_pool*) | median nearest seed |
| :--- | ---: | ---: | ---: | ---: |
| local 18 — *Cool* | 0.295 | 0.415 | **0.515** | 0.689 |
| inherited 11 — *Cool* | 0.219 | 0.377 | **0.502** | 0.692 |
| local 18 — *Mellow* | 0.313 | 0.451 | **0.554** | 0.730 |
| inherited 11 — *Mellow* | 0.167 | 0.282 | **0.454** | 0.766 |

**The boundaries land in the same place**: `excl_pool = 1000` cuts at ~0.50–0.55 under both, and the median nearest-seed distance is within a few percent. The one difference favours the new metric: passages within half the boundary — the near-duplicate zone — drop from 16–59 to **4**, so the gathered pool is less dominated by near-identical recordings. `decay = 0.96` stood too: ×1.000 at rank 0, ×0.130 at rank 50, ×0.018 at rank 99. Settled then, for this question; changed since for another `[SPEC-DIR-207]`.

**`[SPEC-DIR-207]` The decay is 0.91 since 2026-12-03, for smoother transitions** (the maintainer, who puts them ahead of variety). ×0.39 at rank 10, ×0.009 at rank 50, ×0.0001 at rank 99. Chosen from a sweep of simulated years over the hub's pair of 2026-11-30 `[SPEC-FDR-097]`: each step steeper bought less smoothness, at about the same rise in transitions heard again. A year at 0.91 against the year at 0.96 (run 6 of `data/sim/results.db`):

| | 0.96 | 0.91 |
| :--- | ---: | ---: |
| consecutive picks: distance, median | 0.527 | 0.471 |
| consecutive picks: angle from the library mean, median | 50.8° | 45.3° |
| transitions heard before that year | 3.0% | 5.9% |
| passages never played, artists played | 32.3%, 991 | 31.6%, 991 |
| Christmas plays | 2,656 | 2,623 |

What is played does not narrow: the decay acts only inside the 100 that Stages A and B chose. The same songs follow each other more often. The Christmas reserve then kept the list's last places, so it counted them against the decay to keep its share `[SPEC-XMR-035]`; since 2026-12-07 it spreads them through the list, where the decay leaves its share alone `[SPEC-XMR-040]`. One seed; the 2,623 includes the reserve's one-hour cap `[SPEC-XMR-050]`.

**`[SPEC-DIR-208]` Each player may set its own decay, from 0.85 to 0.98, both included; 0.91 when unset** (the maintainer, 2026-12-03). *Rank decay* on the Lempi skin's Settings page, whose note says the default. It is kept as `rank_decay` in the player's `player_settings`, never shared, live from the next pick, as the Christmas switch is `[SPEC-XMR-080]`. `POST /director/decay/:value` refuses anything outside the range, or not a number, with 400; a stored value out of range reads as 0.91, and the Director holds any value it is given to the range. The page sends nothing out of range: the box goes back to the value in force and a note gives the range and the default. The snapshot carries `rank_decay` with `rank_decay_min`, `rank_decay_max` and `rank_decay_default`. The Christmas reserve counts its places against the decay in force `[SPEC-XMR-035]`, and both measures of likeness draw at it `[SPEC-FDR-012]`. From the sweep, 0.85 is the smoothest and repeats transitions most; 0.98 is looser than the 0.96 of before.

---

## 9. Open

1. **`[SPEC-DIR-210]` Eligibility is evaluated at selection time**, not projected to estimated play time — MuLibPlay's explicit `TODO`. *Closed 2026-11-01, at the maintainer's direction*: everything is judged at the projected start `[SPEC-DIR-186]`. It had been deferred until MuLibPlay's selections were reproduced `[GDE-PHS-030]`; Lempi now departs from them here as it does in the artist ramp `[SPEC-DIR-117]`, and a comparison must project as Lempi does.
2. **`[SPEC-DIR-212]` Passages without flavor as a true last resort** `[SPEC-DIR-147]` — *closed 2026-11-01*: built on every path, at the maintainer's direction.
3. **`[SPEC-DIR-215]`** Whether Like-Taste should age or cap. Likes accumulate without bound; a handful of curated seeds could be swamped.
4. **`[SPEC-DIR-220]`** Taste per listener, and a shared queue between listeners — McRhythm's multi-user model is inherited but undecided `[REQ002 §8]`. One of several possible future directions, as is Dislike-Taste beyond its filter `[SPEC-DIR-150]`.
5. **`[SPEC-DIR-222]` The Dislike filter runs only when the slot has seeds** `[SPEC-DIR-150]`. With none, Stage B is bypassed and a Dislike does nothing. The Christmas reserve's fillers obey the same rule, through the same function (`shape::too_disliked`) `[SPEC-XMR-050]`. *Left as it is on the maintainer's word, 2026-11-13, to revisit once dislikes take shape in the general implementation.* Changing it in that one function changes it for both.
6. Startup and the fallbacks have their own open items: `[SPEC-DIR-235]`, `[SPEC-DIR-238]` and `[SPEC-DIR-245]` in [SPEC074](SPEC074-when-the-director-cannot-choose.md).

---

**Traceability:** `[SPEC-DIR-100..222]` · `[SPEC-DIR-225..245]` in [SPEC074](SPEC074-when-the-director-cannot-choose.md) · Stage A `[SPEC-DIR-110..137]` in [SPEC037](SPEC037-eligibility-and-frequency.md) · derived from `[GDE-PD-010..050]`, `[GDE-MCR-070]`, `[SPEC-FD-040]`
