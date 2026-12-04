# GUIDE041: Simulating a Year of Play

**Guide — Tier 2 · how to run the real Director for a year over a copy of a pair, report on what it played, and compare default tunings · written 2026-11-30**

`playsim` runs the Program Director for a year over a copy of a pair. It keeps every pick, and `tools/simreport.py` reports on them. It answers questions like "how much of the library would never play?" and "what changes if a recording's default rotation is shorter?" with the real selection code, not a model of it. The player is not involved. Its history, its settings and its running state are never touched.

> **Related:** [SPEC078](spec/SPEC078-a-christmas-reserve.md) `[SPEC-XMR-100]` (`seasonsim`, the same loop for one season) · [SPEC009](spec/SPEC009-program-director.md) (the Director) · [CLAUDE.md](../CLAUDE.md) §12 (why a pair is copied by SQLite, never by file)

---

## 1. What it runs

**`[GDE-SIM-010]` The real Director, one pick at a time, for `--days` days.** Starting at local midnight of `--from`:

- each pick is chosen when it starts, by `decide`. When nothing is eligible it uses `decide_relaxed`, as the session does;
- it is then marked and settled as a play, as a passage that plays through is, and the clock moves on by the passage's length;
- the last *queue depth* picks are kept out of the next one.

The player's settings come from the copy: queue depth, suppression windows, profanity tolerance, a held slot, both time scales and the Christmas reserve's switch (`--christmas on|off` overrides that switch). The programme slots follow the simulated clock.

**Pause slots are honoured** ([SPEC086](spec/SPEC086-pause-slots.md) `[SPEC-PAU-070]`): while one is on air nothing is picked, as if Play were never pressed, and `runs.paused_s` records how long. A programme with Pause slots is how a simulated year gets the silent hours a real one has.

**Nothing is skipped and nobody queues by hand.** Outside Pause slots every passage plays whole and back to back, about 335 picks a day. A real player plays fewer, because it is paused and skipped. Read its figures as *the Director's own tendency*, not a forecast of a particular household.

**`[GDE-SIM-015]` Runs are reproducible for about 83 days, not a year.** The same pair, `--from`, `--seed` and defaults give the same plays. Two 2-day runs on 2026-11-30 matched pick for pick, and two 90-day runs of one build on 2026-12-02 matched for 27,935 picks, then parted at the next, at the same pick both times ([SPEC085](spec/SPEC085-flavor-direction.md) `[SPEC-FDR-070]`). Something chosen per process decides a near-tie there. The suspect is β estimated by walking a `HashMap`, which is unconfirmed. **Different builds part earlier**, at pick 17,648, even from one source: LTO on and off differ there, since floating-point detail such as `powi` may be compiled differently. Until both are fixed, read a year-long difference smaller than two runs of one build differ by as noise. Runs 6 and 7 in `data/sim/results.db` are such a pair.

## 2. Why it cannot affect the player

**`[GDE-SIM-020]` Three things keep it apart:**

1. **It reads a snapshot, not the live pair.** `simreport.py snapshot` copies both halves using SQLite's backup, which under WAL holds up neither the player nor the star sync, and checks each copy with `quick_check`. It never copies a file byte by byte `[SPEC-STAR-105]`.
2. **It opens the snapshot read-only**, through `Library::open_split`, and the Director holds the run's plays in memory. `playsim` refuses an `--out` that names either half of the pair.
3. **The default override exists only in the simulation.** `Director::set_default_tunings` is called by `playsim` alone. A Director that is never told otherwise weighs on the `DEF_*` constants, exactly as before. The constants are folded in when weighing, not when loading, so a value the listener set stays as set and a value left NULL beside it takes the current default (`changed_defaults_reach_only_what_was_never_set`).

## 3. Running one

```
python tools/simreport.py snapshot data data/sim/pair-2026-11-30
player/target/release/playsim --listener data/sim/pair-2026-11-30/listener.db \
    --library data/sim/pair-2026-11-30/library.db --out data/sim/results.db \
    --from 2026-11-30 --days 365 --seed 1 --label baseline
```

Add `--nearest 5` to derive the recording values from flavor neighbours `[GDE-SIM-050]`. Add `--similarity direction` to shape and order by distance and direction rather than distance alone ([SPEC085](spec/SPEC085-flavor-direction.md) `[SPEC-FDR-010]`). The run's opening lines give the constants it measured, and `runs.similarity` records the choice; every run before it is `distance`.

Build it with `env -u CC cargo build --release --bin playsim` (CLAUDE.md §2). A pick takes about 15 ms on the desktop, so a year of about 123,000 picks takes about half an hour. Progress prints every 30 simulated days. `data/sim/` is untracked, as the rest of `data/` is.

**`[GDE-SIM-025]` Keep `--from`, `--seed` and the snapshot the same across runs you mean to compare.** A run that starts on another day meets December at another point, and a different snapshot holds a different history.

## 4. The defaults, and what "hand rated" means

**`[GDE-SIM-040]` Six values replace the defaults, and only where the listener set nothing** `[SPEC-DIR-120]`:

| option | default | means |
| :--- | ---: | :--- |
| `--rec-rotation` | 2.0 | a recording is blocked for 10^2.0 h = 4.2 days after it plays |
| `--rec-recovery` | 2.6 | it then ramps back to full weight over 10^2.6 h = 16.6 days |
| `--rec-restraint` | 0.0 | its weight multiplier, on the same scale the preference panel shows |
| `--art-rotation` | 1.0 | an artist is blocked for 10 hours after anything crediting it plays |
| `--art-recovery` | 1.0 | and recovers over 10 hours |
| `--art-restraint` | 0.0 | the artist's own weight multiplier |

These are the values the preference panel shows as "at the default". Each run records all six, and `changed` names those that differ from the player's own.

**`[GDE-SIM-045]` "Hand rated" means the passage's recording has a rotation, recovery or restraint the listener set** in `listener_preferences`. A row in which all three are NULL does not count. An artist's own values are counted separately, as `artist_rated`. On the hub's pair of 2026-11-30, 29% of passages were hand rated and **86% credit an artist who is**. So the artist defaults reach only about one passage in seven, and the recording defaults reach about seven in ten.

**`[GDE-SIM-050]` `--nearest K` replaces the recording defaults with values from neighbours by flavor.** Before the first pick, `Director::nearest_tuned` takes each recording a radio passage carries that leaves any of the three values unset. It finds the *K* recordings nearest to it by flavor distance `[SPEC-FD-040]` that have all three set, with ties going to the lower MBID. For each unset value, it uses the mean over those *K*. A value the listener set stays as set. Two options choose the mean (`NearestRule`):

| option | `equal` / `log` (the default) | `inverse` / `linear` |
| :--- | :--- | :--- |
| `--nearest-weight` | each neighbour counts the same | each counts as 1/distance, so the nearest counts most |
| `--nearest-mean` | on the stored scale: neighbours at 1 day and 100 days give 10 days | in the panel's units: 1 day and 100 days give 50.5 days, and a preference is averaged as its "times as often" |

`--untuned-artist-cooldown X` multiplies a derived cooldown's time by *X* (adds log10 *X* on the stored scale) for a recording none of whose credited artists has a value set. It applies only to a derived cooldown, never to one the listener set.

- **Derived, never set.** The values are held apart from the listener's (`Director::set_derived_tunings`). They go to `derived_tunings` and `derived_neighbours`, not to `listener_preferences`. `hand_rated` never counts them; `passages.derived` marks the passages they reached.
- **Computed once per run**, in about 3 s for 9,000 recordings against 3,400 fully tuned ones (2026-11-30).
- **Where it falls back.** A recording without flavor, and a passage without a recording, keep the defaults (`--rec-*`). The run's opening lines count both.
- **The artist defaults are untouched**: the derivation is for recordings only.
- **Run 5's rule is the player's since 2026-11-30**: `--nearest 5 --nearest-weight inverse --nearest-mean linear --untuned-artist-cooldown 2`, which is `NearestRule::SIMILAR` [SPEC083](spec/SPEC083-similar-song-values.md) `[SPEC-SSD-010]`.

## 5. The results, and the reports

**`[GDE-SIM-030]` One results database holds every run.** Its tables:

| table | one row per | holds |
| :--- | :--- | :--- |
| `runs` | run | its parameters, the six defaults, `nearest`, `nearest_weight`, `nearest_mean`, the build, pick counts, `stopped_at` if it ran out of choices |
| `passages` | run × radio passage | uid, mbid, title, artist, album, length, `held`, `christmas`, `hand_rated`, `artist_rated`, `derived`, and the recording's tuning as that run weighed it |
| `derived_tunings` | run × recording | the mean values `--nearest` gave it `[GDE-SIM-050]` |
| `derived_neighbours` | run × recording × rank | each neighbour's MBID and its distance, nearest first |
| `plays` | pick | `at` (unix seconds), `passage_id`, `relaxed`, `place` (`flow`, `moved_up`, `filler`, `backfill` `[SPEC-XMR-040]`) |
| `play_counts` (view) | run × passage | `passages` with a `plays` column |

`simreport.py RESULTS COMMAND` reads it read-only:

| command | gives |
| :--- | :--- |
| `runs` | every run, with what it changed |
| `report [--run N] [--top 25]` | summary, never-played shares, a play-count distribution for hand rated and not, most-played passages, artists by plays, and the not-hand-rated passages that played most |
| `unrated [--run N]` | every not-hand-rated passage that played, by play count |
| `passages [--rated yes/no] [--never] [--min-plays N] [--artist TEXT]` | any other list of passages |
| `artists [--run N]` | every artist: plays, share, passages played of held, plays per passage |
| `compare [N N ...]` | runs side by side: defaults, never-played shares, plays of the not hand rated |
| `sql "SELECT ..."` | anything else, over the tables above |
| `forget --run N` | removes a run; the only command that writes |

Every list takes `--csv FILE`. `--run` defaults to the newest run.

## 6. What it does not model

**`[GDE-SIM-060]` Read each figure against what was left out:**

- **listening**: skips, dequeues, pauses other than Pause slots, hand-queued passages, and silent hours the programme does not mark. Each of these changes the history the next pick sees;
- **the rest of the fleet**: plays made elsewhere do not arrive. Each node's history is its own, as in life `[REQ-PD-113]`;
- **a library that grows**: what gets added, re-rated or held during the year;
- **taste**: likes and dislikes stay as they were in the snapshot.

## 7. Open

**`[GDE-SIM-900]` Runs so far are in `data/sim/results.db` on the desktop.** This guide does not record their figures: a second record of a measurement goes stale. Variance across seeds is not yet measured. Until it is, give any difference between two runs smaller than a seed-to-seed spread the benefit of the doubt.
