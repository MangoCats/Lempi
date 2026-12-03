# SPEC085: Flavor Direction

**Design Specification — Tier 2 · written and built 2026-12-02 · experimental, behind a switch**

The Director judges how alike two songs are by flavor distance alone. This spec adds a second judgement beside it: whether two songs differ from the library's average *in the same way*. It is a switch. With the switch at *distance*, the Director is the Director it was, pick for pick.

> **Related:** [SPEC005](SPEC005-flavor-distance.md) `[SPEC-FD-040]` (flavor distance) · [SPEC009](SPEC009-program-director.md) (the Director; Stages B and C) · [SPEC083](SPEC083-similar-song-values.md) (similar-song values, which this leaves on distance) · [GUIDE041](../GUIDE041-simulating-a-year-of-play.md) (the simulation that compared the two)

---

## 1. The switch

**`[SPEC-FDR-010]` `Similarity` is `Distance` or `Direction`; `Distance` is the default and is the Director before this spec, exactly.** It is held by the Director (`set_similarity`), and reaches:

| what | in Direction mode | where |
| :--- | :--- | :--- |
| Stage C's flow order | ordered by the direction score from the queue tail | `Director::roulette` |
| the Christmas reserve's fillers, with no seeds | ordered as Stage C orders | `christmas_fillers` |
| Stage B's prune and gather | **by distance**, unless a simulation sets otherwise `[SPEC-FDR-065]` | `shape_by`, `nearest_seed_by` |

**The lottery is reached only through rank.** Stage D's odds are the Stage A weight × 0.96^rank, the rank being the place in Stage C's order. So direction moves a candidate up or down and its odds follow its place; how much better it scored is not used. Distance's own order works the same way.

It does **not** reach:

- **The Dislike.** `DISLIKE_RADIUS` is a radius in distance, the only unit it was ever set in. It stays one.
- **Similar-song values** `[SPEC-SSD-010]`. A recording's unset values still come from its five nearest rated recordings *by distance* (the maintainer, 2026-12-02).
- **The record.** `why.flow_distance` stays a distance in both modes, so a pick's panel compares across modes.

In `Distance` mode every call is the `distance(schema, candidate, reference)` call the code made before, with the same arguments in the same order: `measure` dispatches to it, and `shape` and `nearest_seed` are now `shape_by` and `nearest_seed_by` at `Distance`. That is tested to the bit (`distance_mode_is_distance_exactly`) and was checked over a simulated year `[SPEC-FDR-070]`.

## 2. The score

**`[SPEC-FDR-020]` Distance and direction share the score, by how far from the mean the two songs are** (the maintainer, 2026-12-02):

```
S(ref, cand) = (1 − w)·D/D̃  +  w·θ/θ̃  +  κ·|r(cand) − r(ref)|/R̃

w  = 0.75 · min(1, min(r(ref), r(cand)) / r̃)       r̃ the median length
D  flavor distance [SPEC-FD-040], unchanged
θ  degrees between u(ref) and u(cand)
r  = |u|, how distinctive
u(x) per characteristic c:  (x_c − μ_c) · √w_c / β_c
```

- **`μ` is the library's mean flavor**, class by class, so a direction says *how this song differs from the average*, and its length *how much*. Every characteristic is weighted by the same β and reliability distance uses.
- **`w` follows the shorter of the two.** If either song sits on the mean, the score is distance alone. Direction's share rises with the shorter length to the cap at the median, and stays there. The cap was 0.5, so that distance always had at least half the say (the maintainer). It is 0.75 since run 11 matched the alignment of 0.5 in both stages for half the distance, with smooth transitions put first (the maintainer, 2026-12-02) `[SPEC-FDR-065]`.
- **`κ`** is 0 by default (`DIRECTION_RADIAL_WEIGHT`); `playsim --radial-weight` sets it per run.
- **Shared characteristics only**, as distance is `[MFL-DIST-010]`. Both lengths are taken over what the two share, so a partial vector is not read as a short one.
- **S is `None` exactly where distance is**, so "cannot be measured" still sorts last `[SPEC-DIR-147]`.

**Why the weight follows the shorter length.** Near the mean, a small change in flavor swings the direction a long way. The blandest 5% of songs sit 41° from their ten nearest neighbours, the most distinctive 5% at 21°. The first score (`D/D̃ + 0.5·θ/θ̃ + 0.5·R/R̃`, with `R` the length change relative to the reference) gave the angle twice the weight for the blandest songs that it gave the most distinctive. It also changed half of Stage C's list. This one keeps 81–87% of distance's list, at almost no cost in distance, and gives direction its largest share where direction is most reliable.

**Why direction from the mean, and not the raw vector's angle.** Every characteristic is a distribution summing to 1, so every raw vector has the same total and points into the same corner. Its direction is almost its position: on 759,180 pairs, raw angle ranked songs as distance does at Spearman **0.976**. From the mean, angle and distance correlate at **0.80**: a real second opinion (2026-12-02, 12,653 recordings carrying all 18).

**Why a radial term at all.** For the same move, a candidate further out along the reference's line is at a smaller angle than one further in. So any angle term prefers "more of the same, stronger", and Stage C follows from whatever played last. In 200 paired flow-only chains, 40 picks on, the tail was **1.17×** as distinctive as where it began under this weighting, against **1.02×** under distance; capping the weight changed nothing. Weighting changes how hard the angle pulls, never which way. The radial term values stronger and milder alike, and is the one counter-pull.

Those chains have no seeds and no frequency stage, and a year of the first score showed the pull does not accumulate under the programme's seeds `[SPEC-FDR-060]`. So κ = 0 is a real candidate, and κ is chosen by simulation, not by the chains.

## 3. The constants

**`[SPEC-FDR-030]` `μ`, `r̃`, `D̃`, `θ̃` and `R̃` are measured from the library at each load**, in `FlavorIndex::load`, after β:

- **`μ`** per characteristic over the subjects that carry it, as a centroid is `[SPEC-DIR-150]`.
- **`r̃`**, the median subject's length from `μ`, over what each carries.
- **The three pair medians** over 4,000 fixed pairs, as β is sampled `[SPEC-FD-090]`: distance, angle, and `|r_a − r_b|`.
- **As deterministic as β is.** Subjects are taken in MBID order, so the walk is the same on every load. But β for the `user.*` characteristics is not `[SPEC-FDR-070]`, and the constants scale by it: two processes of one build measured r̃ = 4.2981 and 4.2988 (2026-12-02).
- **Absent where unmeasurable**: fewer than two subjects, or a median of zero. Direction mode is then distance, and `playsim` says so in capitals before the run.

On the hub's pair of 2026-11-30 they came out r̃ = 4.2981, D̃ = 1.0042, θ̃ = 90.52°, R̃ = 0.9601.

Each node measures its own, from the catalogue it holds. They are corpus constants like β, but cheap enough to measure rather than store: one pass for `μ`, 4,000 pairs for the medians.

## 4. Stages B and C, in Direction mode

**`[SPEC-FDR-040]` The stages do what they did, by another measure.** Stage B still prunes to `EXCL_POOL` nearest any seed and gathers per seed `[SPEC-DIR-145]`. Stage C still sorts nearest the tail first, shuffles the unmeasured, and cuts to `RAND_POOL`. Rank decay and the roulette are unchanged `[SPEC-DIR-165]`. Stage B still never touches a weight `[SPEC-DIR-100]`.

For simulation only, `set_direction_stages` lets direction reach one stage and not the other, and `set_direction_weight_cap` moves the cap (`playsim --direction-stages`, `--direction-cap`). The player reaches Stage C only, at the cap of §2; `playsim`'s defaults are the player's.

**`[SPEC-FDR-090]` Direction mode's lottery can be set, for simulation.** `Lottery::Rank(d)` draws on `d^rank` in place of 0.96. `Lottery::Score { half_rank: h }` draws on the score itself: odds halve for every step the size of the gap between the best score in the list and the h-th best. Where scores are evenly spaced, `h` = 16 matches 0.96 per rank; where the best stand clear, they draw clearly more. A passage with no score is odded by its place. Both apply only in direction mode with a flow order (`playsim --direction-lottery rank:D|score:H`). The default is `Rank(0.96)`, which leaves Stage D's line exactly as it was. Neither has been simulated.

**`[SPEC-FDR-050]` A record says which measure chose it.** In Direction mode every `stages` string ends `; likeness by distance and direction`, the relaxed fallback's included. In Distance mode the strings are unchanged.

## 5. A simulated year

**`[SPEC-FDR-060]` §2's score follows a little more closely in kind, at a little more distance, and plays more of the library; the first score followed worse on both.** Year-long `playsim` runs over the hub's pair of 2026-11-30, from 2026-11-30, seed 1, with SPEC083's rule (`--nearest 5 --nearest-weight inverse --nearest-mean linear --untuned-artist-cooldown 2`), differing only in the measure. Runs 6, 8 and 9 in `data/sim/results.db`:

| | run 6, distance | run 8, first score | run 9, §2, κ = 0 |
| :--- | ---: | ---: | ---: |
| picks | 121,699 | 123,979 | 123,713 |
| never played | 32.3% | 30.1% | 31.1% |
| artists played | 991 | 1,009 | **1,021** |
| consecutive picks: distance, median | 0.527 | 0.574 | 0.538 |
| consecutive picks: angle, median | 50.8° | 54.7° | **49.5°** |
| ten picks apart: distance, median | 0.739 | 0.762 | 0.754 |
| how distinctive, median, by quarter | 4.05 4.01 4.01 4.02 | 4.17 4.12 4.12 4.11 | 4.19 4.13 4.13 4.14 |

The flavor figures cover every pick, and are SPEC005's distance and the angle from the library mean. Distance run on the branch build (run 7) differs from run 6 by at most 0.002 and 0.1° on each, which is the yardstick for noise.

- **The first score made transitions rougher by both measures**, farther *and* less aligned: its radial term chose by matching distinctiveness ahead of both.
- **§2's score did what direction was for.** Consecutive picks were 1.3° better aligned, for 2% more distance, and it reached 30 more artists than distance.
- **The drift the chains showed did not accumulate over a year**, under either score. Picks were about 3% more distinctive, a level reached in the first quarter and held: the programme's seeds hold it.
- **Both direction runs made 1.7–1.9% more picks**, so they chose shorter passages on average. Not explained.

**`[SPEC-FDR-065]` Stage C's direction buys alignment, and Stage B's buys variety and most of the distance.** Three more years, as run 9 but with direction reaching one stage, or with another cap. Changes from run 6:

| run | stages | cap | next-pick distance | next-pick angle | artists | never played |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: |
| 9 | B and C | 0.5 | +0.011 | −1.3° | 1,021 | 31.1% |
| 10 | C only | 0.5 | +0.004 | −0.9° | 991 | 32.0% |
| 12 | B only | 0.5 | +0.008 | −0.4° | 1,013 | 31.7% |
| 11 | C only | 0.75 | +0.006 | **−1.3°** | 993 | 31.6% |

The two stages' effects roughly add. Run 11 matches run 9's alignment at about half its distance. **No run improved alignment for free.** Preferring a better-aligned candidate sometimes passes over the nearest, so the choice is a rate, and Stage C's is about twice Stage B's.

So κ stays 0. In the chains a radial term bought little against drift (1.11× at κ = 0, 1.07× at 0.2) and spent the alignment gain to do it (25.0° between picks at κ = 0, 28.8° at 0.2, against distance's 28.3°). The year shows no drift for it to cure.

**`[SPEC-FDR-080]` Considered: passes rather than one score** (the maintainer, 2026-12-02). Each measure removes its share of the excess, weakest first: 10% by length change, 30% by angle, the last 60% by distance. **As proposed it is distance alone.** From the whole library down to Stage C's 100, it kept 100% of distance's list in every length group, and every chain step was distance's. Distance's nearest are already aligned and alike in length, so the vetoes only remove what distance would never have reached. A pass has influence only where it removes what a later pass would keep; its share of the removals does not set that.

Reversed (distance to 250, then the worse-aligned half, then length to 100) it does bite, but trades worse than §2's score: 66–71% of distance's list kept, 2.6% more distance, and no gain in alignment (26.8° between picks, against 25.0°). A pass is a hard veto, with no trade between a little distance and a lot of angle. It also works on ranks, so it loses *how much* better one candidate is, which is what the near-the-mean weighting needs.

**`[SPEC-FDR-070]` Distance mode is the Director before this spec, pick for pick as far as any two builds of one source agree.** Two things limit how far a pick-for-pick test can reach, and both were there before this spec:

- **Pick 27,936 is decided per process.** Two runs of one unmodified build (1952ac3) part there, so `playsim` is not reproducible past it `[GDE-SIM-015]`. The cause is very likely β for the `user.*` characteristics, estimated by walking a `HashMap` `[SPEC-FD-090]`, which Rust orders differently in every process. r̃, computed in a fixed order from β, came out different in two processes of one build.
- **Pick 17,648 is decided by the compiler.** The unmodified source built with LTO off parts from the same source built with LTO on at pick 17,648, and from there matches this spec's build in distance mode for all 60 days run. The likeliest cause is the roulette's `RANK_DECAY.powi(rank)`, whose precision Rust documents as unspecified, so how it is inlined can move the last bit of a weight.

So 1952ac3's own release build and this spec's agree for 17,647 picks, part where the unmodified code also parts under another build setting, and run on together after it. The branch build *before* §2's revision matched 1952ac3 for all 30,365 picks of 90 days. A year of distance on this branch (run 7) differs from run 6 by at most 0.002 on each figure of `[SPEC-FDR-060]`.

## 6. Open

**`[SPEC-FDR-900]` Not yet done:**

- **The listener's switch.** Settings in the Lempi skin, a `player_settings` key, a route and the snapshot field, as the Christmas reserve's switch has `[SPEC-XMR-080]`. Until then only `playsim --similarity` reaches it.
- **κ.** Zero, chosen by simulation `[SPEC-FDR-060]`.
- **The lottery.** With 0.96 per rank the median pick is about the 17th of 100 (from the decay alone), so most of a transition's distance comes from the draw's spread, not from the order. Odds that use the score's size, in direction mode only, are the larger lever for smoothness. They are not yet simulated, and would cost variety.
- **Perceptual check.** SPEC005's retrieval test `[SPEC-FD-060]` has not been run on the score.
- **Variance across seeds** `[GDE-SIM-900]`, for both runs.
