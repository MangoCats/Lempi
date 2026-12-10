# SPEC083: Similar-Song Values

**Design Specification — Tier 2 · written and built 2026-11-30**

A song you have not rated by hand plays on the Director's default cooldown, recovery and preference. This spec gives such a song the values of the songs most like it that you have rated, chosen by flavor distance. Your own values are never changed, and nothing changes until you ask for it.

> **Related:** [SPEC009](SPEC009-program-director.md) (the Director) `[SPEC-DIR-120]` (the defaults this stands in for) · [GUIDE041](../GUIDE041-simulating-a-year-of-play.md) (the simulation that chose this rule) · [SPEC005](SPEC005-flavor-distance.md) `[SPEC-FD-040]` (flavor distance)

---

## 1. The rule

**`[SPEC-SSD-010]` A recording's unset values come from its five nearest fully rated recordings, by flavor.** These are the steps:

1. Take every recording a radio passage carries that leaves any of rotation (cooldown), recovery or restraint (preference) unset.
2. Find the five recordings nearest it by flavor distance that have **all three** set.
3. Weigh each of the five by 1/distance, so the nearest counts most. Ties go to the lower MBID.
4. Average each value in the panel's units: cooldown and recovery in hours, preference as its "times as often". So 1 day and 100 days give 50.5 days, not 10.
5. Double the cooldown's time when none of the artists the recording credits has a value set.

A value the listener set stays as set. This is `NearestRule::SIMILAR` with `SIMILAR_K = 5` (`Director::nearest_tuned`).

It was chosen on 2026-11-30 from five year-long `playsim` runs over the hub's pair (run 5 in `data/sim/results.db`). Against the defaults, the share of library never played fell from 44.3% to 32.4%. Songs not hand rated that played 40 times or more fell from 568 to 73. Fixed 14 d / 31 d defaults spread play further (30.5%, none at 40 or more) but give every song the same values. The maintainer chose the similar-song rule.

## 2. When values are made

**`[SPEC-SSD-020]` Nothing is derived until the listener asks, and they cannot ask until 50 recordings are rated by hand.**

- **Rated by hand** means the recording has any of the three values set in `listener_preferences`.
- **Recompute all** is the request. It is the Settings button `[SPEC-SSD-060]`, or `POST /director/similar/recompute`. It recomputes every recording's values at the next Director rebuild and replaces all that were stored.
- **Below `SIMILAR_MIN_HAND_RATED` (50)**, the button is disabled and says why, and the route answers 409 with the same sentence. A request that reaches the rebuild anyway is refused, and the refusal is logged.
- **Until the first recompute**, every song plays on the defaults exactly as before. Deploying this changes no selection.

**`[SPEC-SSD-040]` After a recompute, songs that arrive are handled at the next build.** A recording that leaves a value unset and has no stored assignment is handled at each build after the Director loads:

- **With at least 50 rated by hand**, it gets its similar-song values.
- **With fewer**, it is *pinned to the defaults*: a row under the rule `defaults`, which no build reads as values. It stays on the defaults until it is edited by hand or the next recompute replaces it.

A recording whose values were made by another rule also stays as it is until a recompute. Rated songs that sound like a song can change, and its values do not follow on their own. That is the maintainer's choice (2026-11-30): recompute on demand, not on every change. Recomputing on every save would cost about a minute of CPU on a Pi Zero 2 W each time.

## 3. Where they are kept

**`[SPEC-SSD-030]` In `listener_derived_tunings`, never in `listener_preferences`.** It has one row per recording:

| column | holds |
| :--- | :--- |
| `mbid` | the recording |
| `rotation`, `recovery`, `restraint` | the values, on the stored scale |
| `neighbours` | JSON `[[mbid, distance], ...]`, nearest first |
| `rule` | the rule and K that made it, `NearestRule::tag`, e.g. `k5 inverse linear artist-x2`; or `defaults` |
| `computed_at` | when |

- **Who reads it.** `Director::load` reads rows under the current rule's tag as values, and every row as *assigned*.
- **Where it lives.** It is in the listener half (`LISTENER_TABLES` in `pair.rs` and `split_database.py`). `PlayerStore` creates it on open.
- **What does not carry it.** It is not merged by star sync (rule `LOCAL` in `star_merge.py`, so each node's copy keeps its own rows), and it is not in a backup, because it is derived. Each node computes its own from the preferences that sync and the catalogue it holds.
- **The marker.** `player_settings.similar_recomputed_at` records the last recompute.

**`[SPEC-SSD-050]` Only a player that writes its history writes these values.** A follower reads what it is given, `mpd_direct` reads them at its own rebuild, and a phone's Director reads them if the table is there, which it is not yet. The work runs on the rebuild thread, after the Director is built and before it is handed over. A build therefore never plays on values it has not stored. Every outcome is logged with this spec's tag: a recompute, new songs given values, new songs pinned, and a refusal.

## 4. What the listener sees

**`[SPEC-SSD-060]` Settings → "Similar-song values" → Recompute all.**
- **The button.** It is disabled until 50 recordings are rated by hand, with a note giving the count. When available, the note says what the button does and when it last ran.
- **The read.** `GET /director/similar` gives `hand_rated`, `needed`, `available`, `recomputed_at`, `derived`, `pinned` and the sentence.

**`[SPEC-SSD-070]` The preference panel never shows a derived value as the listener's own.**
- **The server.** `GET /preference/recording/<mbid>` gives the similar-song values as `defaults`, with `defaults_from: "similar"` and `similar_from` (how many neighbours).
- **The panel.** It shows an unset field as "(from 5 similar songs)" where it used to show "(default)", and centres the slider there. Reset clears the listener's value back to it.

**`[SPEC-SSD-075]` The Lempi skin names the similar songs under the panel's heading.** Asked for by the maintainer, 2026-12-09.
- **The server.** The same read gives `similar`: each neighbour, nearest first, with its `mbid`, `distance`, `title`, `artist`, `album`, and the `rotation`, `recovery` and `restraint` the listener has set on it now.
- **The table.** Artist, Album, Title, Cooldown, Recovery, Preference, in the sliders' units. It shows only while a field is unset, so the panel is showing a derived value. A slot opts in with `data-similar-songs`, and only the Lempi skin's does.
- **What it does not show.** The weights and the cooldown doubling of `[SPEC-SSD-010]`, so the rows explain the values without summing to them. A song re-rated since the last recompute shows its new value here, and the derived value does not follow until the next recompute `[SPEC-SSD-040]`.

## 5. Open

**`[SPEC-SSD-900]` Three things are not yet done.**
- **Phones.** No phone runs this yet (the maintainer, 2026-11-30).
- **Artists.** The artist defaults are untouched; only recordings take values from neighbours.
- **Stale values.** Whether a recompute should also run on a schedule is open. Until it does, values made before many new ratings go stale until someone presses the button.

---

**Traceability:** `[SPEC-SSD-010..900]` · cites no requirement · footer added 2026-12-10 from the document's own tags
