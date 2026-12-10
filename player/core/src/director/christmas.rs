//! The Christmas reserve: in the run-up to Christmas, some of the roulette's
//! places are kept for Christmas passages `[SPEC078]`, and what counts as one
//! is `[SPEC-XMR-015]`.
//!
//! Three pure pieces, kept out of `library` so each can be tested without a
//! database or a clock:
//!
//! - [`christmas_ramp`]: the share of the draw Christmas is to have at a
//!   local instant, 0.0 to 1.0 `[SPEC-XMR-020]`;
//! - [`places`]: how many of the roulette's places that is `[SPEC-XMR-030]`;
//! - [`reserve`]: the roulette list with those places filled, and spread
//!   evenly through it `[SPEC-XMR-040]`;
//!
//! and [`ARTIST_GAP_SHARE`], [`ARTIST_RECOVERY_CAP_S`] and [`ROTATION_CAP_S`],
//! what of an artist's rotation and recovery and of the rest still holds for
//! a Christmas passage in the list `[SPEC-XMR-050]`.
//!
//! The ramp is in code for this season, on the maintainer's word
//! (2026-11-09); the curves of `[SPEC-DIR-130]` stay data. What a passage
//! weighs is still Stage A's: this changes **which** passages the roulette
//! draws on and where in its rank they stand, and every passage in a reserved
//! place is weighed by Stage A with rotation cut short, so all of them are on
//! one scale `[SPEC-XMR-040]`.

use std::cmp::Ordering;
use std::collections::HashSet;

use serde::Serialize;

use super::occasion::civil_from_unix;

const MIN: i64 = 60;
const HOUR: i64 = 60 * MIN;
const DAY: i64 = 24 * HOUR;

/// The turns of the ramp, in seconds from local midnight at the start of
/// 1 December `[SPEC-XMR-020]`.
const RISE_FROM: i64 = 6 * HOUR; // 1 December, 06:00
const FULL_FROM: i64 = 24 * DAY + 6 * HOUR; // 25 December, 06:00
const FALL_FROM: i64 = 24 * DAY + 23 * HOUR + 45 * MIN; // 25 December, 23:45
const ZERO_FROM: i64 = 25 * DAY + 6 * HOUR; // 26 December, 06:00

/// How much of an artist's rotation still holds it out of a reserved place
/// `[SPEC-XMR-050]`: a twelfth (the maintainer, 2026-11-14; a sixth from
/// 2026-11-13). The rest of rotation is cut to an hour there, so without
/// this an artist on air could follow itself. A share of each artist's own
/// rotation, after the artist time scale: 50 min on the 10-hour default,
/// 2 h 10 min for an artist held 26 hours.
pub const ARTIST_GAP_SHARE: f64 = 1.0 / 12.0;

/// The longest a recording, work or related rotation holds a passage out of
/// a reserved place `[SPEC-XMR-050]`: an hour, or its own rotation where that
/// is shorter (the maintainer, 2026-12-03). Set aside entirely before, which
/// let a short filler be heard again 26 minutes after it played: 12 times in
/// a simulated December of 2,656 Christmas plays, seven of them on
/// Christmas Day.
pub const ROTATION_CAP_S: f64 = 3600.0;

/// The longest an artist's recovery runs for a Christmas passage weighed
/// with rotation cut short `[SPEC-XMR-050]`: an hour from the artist's last
/// play, or its own recovery where that is shorter (the maintainer,
/// 2026-12-07). Until then it ran the artist's whole recovery, so a
/// Christmas song by an artist heard three hours earlier still weighed a
/// fraction. The gap of [`ARTIST_GAP_SHARE`] is a block and is not changed:
/// past it, an artist heard more than an hour ago costs a Christmas passage
/// nothing.
pub const ARTIST_RECOVERY_CAP_S: f64 = 3600.0;

/// The share of the draw Christmas starts the season at, 1 December 06:00
/// `[SPEC-XMR-020]` (the maintainer, 2026-12-07).
pub const START_SHARE: f64 = 0.025;

/// The share of the roulette's draw Christmas is to have at `local_secs`
/// `[SPEC-XMR-020]`.
///
/// `local_secs` is the listener's wall clock as unix seconds -- the
/// programme's `local_secs` of a pick's projected start `[SPEC-DIR-186]`.
/// Piecewise linear: 0.0 until 1 December 06:00, then [`START_SHARE`],
/// rising to 1.0 at 25 December 06:00, held there until 23:45, falling to
/// 0.0 at 26 December 06:00, and 0.0 for the rest of the year.
///
/// A share, not a place count, since 2026-12-07: the reserved places are
/// spread evenly through the list [`reserve`] builds, so `share × size`
/// places hold that share of the draw at equal weights, whatever the rank
/// decay. Until then they were the list's last places, and the ramp ran from
/// 0.0, a count that the decay turned into a much smaller share.
pub fn christmas_ramp(local_secs: i64) -> f64 {
    let (_, month, day) = civil_from_unix(local_secs);
    if month != 12 {
        return 0.0;
    }
    let t = (i64::from(day) - 1) * DAY + local_secs.rem_euclid(DAY);
    if !(RISE_FROM..ZERO_FROM).contains(&t) {
        0.0
    } else if t < FULL_FROM {
        START_SHARE + (1.0 - START_SHARE) * (t - RISE_FROM) as f64 / (FULL_FROM - RISE_FROM) as f64
    } else if t < FALL_FROM {
        1.0
    } else {
        (ZERO_FROM - t) as f64 / (ZERO_FROM - FALL_FROM) as f64
    }
}

/// How many of a roulette list of `size` places are Christmas's
/// `[SPEC-XMR-030]`: `share × size`, as one of the two whole counts either
/// side of it, chosen by `draw` (uniform in [0, 1)) so that the mean count is
/// exactly `share × size`. Rounded instead, a share of 2.5% of 100 places
/// would be 3 every time, and the curve would rise in steps of a point.
pub fn places(share: f64, size: usize, draw: f64) -> usize {
    if !share.is_finite() {
        return 0;
    }
    let exact = share.clamp(0.0, 1.0) * size as f64;
    let whole = exact.floor();
    let n = if draw < exact - whole { whole + 1.0 } else { whole };
    (n as usize).min(size)
}

/// Where a candidate in the roulette list came from `[SPEC-XMR-040]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// One of Stage C's first `size`, Christmas or not.
    #[default]
    Flow,
    /// A Christmas passage Stage C ranked below its first `size`, taken in
    /// by weight, weighed with rotation cut to an hour `[SPEC-XMR-050]`.
    MovedUp,
    /// A Christmas passage from outside Stage C's list, nearest the
    /// programme's seeds first, weighed with rotation cut to an hour
    /// `[SPEC-XMR-050]`.
    Filler,
    /// A non-Christmas passage from below the cutoff, taking a reserved place
    /// no Christmas passage could fill. **Not given since 2026-12-07**: a
    /// place no Christmas passage fills now simply stays with the passage
    /// that held it `[SPEC-XMR-060]`. Kept so a stored record still reads.
    Backfill,
}

/// What the reserve did to one pick's roulette list, for "why this passage?"
/// `[SPEC-XMR-070]`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize)]
pub struct Reserve {
    /// This player's setting `[SPEC-XMR-080]`.
    pub enabled: bool,
    /// The ramp at the pick's projected start, whether or not it is enabled.
    pub ramp: f64,
    /// Whether the list had a flow order to rank it `[SPEC-XMR-030]`. Without
    /// one the places kept are any of the shuffled pool's, and a backfilled
    /// place holds one of Stage C's own passages, no lower in any order than
    /// those above the cutoff: what the reserve changed is only the Christmas
    /// passages it moved up or added.
    pub ranked: bool,
    /// Places kept for Christmas: 0 when off, out of season, when the
    /// relaxed fallback chose, or when the pool was the last resort.
    pub reserved: usize,
    /// Christmas passages already among Stage C's first `size`, counted
    /// toward `reserved` `[SPEC-XMR-040]`. More than `reserved` when flow
    /// alone listed more; none of them is ever taken out.
    pub listed: usize,
    pub moved_up: usize,
    pub fillers: usize,
    /// Places kept for Christmas that no Christmas passage could fill, left
    /// with the non-Christmas passages that held them `[SPEC-XMR-060]`.
    pub backfilled: usize,
    /// Places were due and none were kept: the pool was Stage B's last
    /// resort, passages without flavor, and the reserve keeps nothing then
    /// `[SPEC-XMR-045]`. Said so that a 0 in season is not left unexplained.
    pub last_resort: bool,
}

/// Where a Christmas passage may come from to fill the reserved places, in
/// the order [`reserve`] takes them `[SPEC-XMR-040]`.
pub struct Candidates<'a, T> {
    /// Christmas passages Stage C ranked below its first `size`, heaviest
    /// first, each already weighed with rotation cut to an hour.
    pub moved: &'a [T],
    /// Christmas passages not in Stage C's list at all, nearest the
    /// programme's seeds first `[SPEC-XMR-050]`.
    pub fillers: &'a [T],
}

/// The roulette list, with `reserved` of its places Christmas's, spread
/// evenly through it `[SPEC-XMR-040]` (the maintainer, 2026-12-07).
///
/// `ranked` is Stage C's whole order -- every passage Stage B gathered, not
/// only the first `size`. With nothing reserved the list is its first
/// `size`, exactly as before. Otherwise:
///
/// 1. The Christmas passages among Stage C's first `size` count toward
///    `reserved`, and all of them stay, however many there are.
/// 2. The places still short are taken by `moved`, then by `fillers`.
/// 3. As many non-Christmas passages as were added leave the list, the
///    lightest by `weight` first, and of two alike the lower in Stage C's
///    order. A short list loses only what it must to stay within `size`.
/// 4. The Christmas passages are put in flow order by `flow_first`, the
///    others keep Stage C's, and the two are interleaved: Christmas at the
///    centre of each of equal stretches of the list ([`interleave`]).
///
/// When Christmas runs short, the places it cannot fill stay with the
/// passages that held them `[SPEC-XMR-060]`.
pub fn reserve<T: Copy>(
    ranked: &[T],
    size: usize,
    reserved: usize,
    is_christmas: impl Fn(&T) -> bool,
    weight: impl Fn(&T) -> f64,
    flow_first: impl Fn(&T, &T) -> Ordering,
    from: Candidates<'_, T>,
) -> (Vec<(T, Place)>, Reserve) {
    let reserved = reserved.min(size);
    let base = &ranked[..size.min(ranked.len())];
    let mut tally = Reserve { reserved, ..Reserve::default() };
    if reserved == 0 {
        return (base.iter().map(|t| (*t, Place::Flow)).collect(), tally);
    }
    tally.listed = base.iter().filter(|t| is_christmas(t)).count();
    let want = reserved.saturating_sub(tally.listed);
    let moved = &from.moved[..want.min(from.moved.len())];
    let fillers = &from.fillers[..(want - moved.len()).min(from.fillers.len())];
    tally.moved_up = moved.len();
    tally.fillers = fillers.len();
    tally.backfilled = want - moved.len() - fillers.len();

    // The non-Christmas passages, heaviest first. The sort is stable, so of
    // two alike the higher in Stage C's order comes first and stays longer.
    let others: Vec<usize> = (0..base.len()).filter(|&i| !is_christmas(&base[i])).collect();
    let mut by_weight = others.clone();
    by_weight.sort_by(|&a, &b| weight(&base[b]).partial_cmp(&weight(&base[a])).unwrap_or(Ordering::Equal));
    let over = (base.len() + moved.len() + fillers.len()).saturating_sub(size);
    let out: HashSet<usize> = by_weight.iter().rev().take(over).copied().collect();

    let mut xmas: Vec<(T, Place)> = base
        .iter()
        .filter(|t| is_christmas(t))
        .map(|t| (*t, Place::Flow))
        .chain(moved.iter().map(|t| (*t, Place::MovedUp)))
        .chain(fillers.iter().map(|t| (*t, Place::Filler)))
        .collect();
    xmas.sort_by(|a, b| flow_first(&a.0, &b.0));
    let rest: Vec<(T, Place)> =
        others.into_iter().filter(|i| !out.contains(i)).map(|i| (base[i], Place::Flow)).collect();
    (interleave(xmas, rest), tally)
}

/// `xmas` spread evenly through `rest`, each keeping its own order
/// `[SPEC-XMR-040]`. Of a list `n` long holding `c` Christmas passages, the
/// `i`th stands at ⌊(i + ½)·n / c⌋: the centre of the `i`th of `c` equal
/// stretches. Centred, not first in each: under a steep decay the first
/// place of the list is worth far more than its share -- at 0.91 per rank one
/// Christmas passage at the top holds 9% of the draw, at the centre 0.1% --
/// and the share of the draw then follows `c / n` from a handful of places
/// up (the maintainer, 2026-12-07).
pub fn interleave<T>(xmas: Vec<T>, rest: Vec<T>) -> Vec<T> {
    let (c, n) = (xmas.len(), xmas.len() + rest.len());
    let mut out = Vec::with_capacity(n);
    let (mut xs, mut rs) = (xmas.into_iter(), rest.into_iter());
    let mut next = 0;
    for k in 0..n {
        // Distinct and below `n` for every i < c, since n ≥ c: one place
        // per stretch, each stretch at least one place long.
        let at = if next < c { (2 * next + 1) * n / (2 * c) } else { usize::MAX };
        let taken = if k == at {
            next += 1;
            xs.next()
        } else {
            rs.next()
        };
        out.extend(taken);
    }
    out
}

/// How many fillers [`reserve`] would place, given these arguments and
/// `movable` Christmas passages below Stage C's first `size`: the places
/// those cannot fill `[SPEC-XMR-050]`. Asked first because fillers cost a
/// pass over every Christmas passage, and are weighed only when this is
/// above 0. The count is `reserve`'s own, so the two cannot disagree.
pub fn fillers_wanted<T>(
    ranked: &[T],
    size: usize,
    reserved: usize,
    is_christmas: impl Fn(&T) -> bool,
    movable: usize,
) -> usize {
    let reserved = reserved.min(size);
    if reserved == 0 {
        return 0;
    }
    let listed = ranked.iter().take(size).filter(|t| is_christmas(t)).count();
    reserved.saturating_sub(listed).saturating_sub(movable)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Local wall-clock seconds for a date and time in December 2026.
    fn dec(day: i64, hour: i64, min: i64) -> i64 {
        // 2026-12-01T00:00 as unix seconds, read as local time.
        const DEC_1_2026: i64 = 1_796_083_200;
        assert_eq!(civil_from_unix(DEC_1_2026), (2026, 12, 1));
        DEC_1_2026 + (day - 1) * DAY + hour * HOUR + min * MIN
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// The four turns, and the year either side `[SPEC-XMR-020]`.
    #[test]
    fn the_ramp_turns_where_it_was_asked_to() {
        assert_eq!(christmas_ramp(dec(1, 5, 59)), 0.0, "before 1 December 06:00");
        assert_eq!(christmas_ramp(dec(1, 6, 0)), START_SHARE, "starts at 2.5%");
        assert!(near(christmas_ramp(dec(13, 6, 0)), 0.025 + 0.975 * 0.5), "half way, 13 December 06:00");
        assert!(christmas_ramp(dec(24, 23, 59)) < 1.0);
        assert_eq!(christmas_ramp(dec(25, 6, 0)), 1.0, "full at 25 December 06:00");
        assert_eq!(christmas_ramp(dec(25, 23, 44)), 1.0, "held through the day");
        assert_eq!(christmas_ramp(dec(25, 23, 45)), 1.0, "and falls from 23:45");
        let mid = dec(25, 23, 45) + (dec(26, 6, 0) - dec(25, 23, 45)) / 2;
        assert!(near(christmas_ramp(mid), 0.5), "half way down");
        assert_eq!(christmas_ramp(dec(26, 6, 0)), 0.0, "gone at 26 December 06:00");
        assert_eq!(christmas_ramp(dec(31, 23, 59)), 0.0, "and stays gone");
        assert_eq!(christmas_ramp(dec(1, 0, 0) - 1), 0.0, "30 November");
        assert_eq!(christmas_ramp(dec(32, 0, 0)), 0.0, "1 January");
        assert_eq!(christmas_ramp(dec(1, 0, 0) - 200 * DAY), 0.0, "May");
    }

    /// Linear between the turns: 2.5% at the start, 100% at Christmas, so
    /// each point of share is 5.91 hours of the 24 days' rise.
    #[test]
    fn the_rise_is_linear() {
        let a = christmas_ramp(dec(7, 6, 0));
        let b = christmas_ramp(dec(19, 6, 0));
        assert!(near(a, 0.025 + 0.975 * 0.25) && near(b, 0.025 + 0.975 * 0.75), "{a} {b}");
        let mid = christmas_ramp(dec(13, 6, 0));
        assert!(near(a + b, 2.0 * mid), "{a} {mid} {b}");
    }

    /// The count is one of the two either side of `share × size`, and its
    /// mean over the draw is exactly that `[SPEC-XMR-030]`.
    #[test]
    fn places_are_the_share_on_average() {
        let draws: Vec<f64> = (0..10_000).map(|i| (f64::from(i) + 0.5) / 10_000.0).collect();
        for size in [37usize, 100, 8_250] {
            for share in [0.0, 0.025, 0.1, 0.374, 0.5, 0.99, 1.0] {
                let counts: Vec<usize> = draws.iter().map(|&u| places(share, size, u)).collect();
                let exact = share * size as f64;
                assert!(counts.iter().all(|&n| (n as f64 - exact).abs() < 1.0), "{share} of {size}");
                let mean = counts.iter().sum::<usize>() as f64 / draws.len() as f64;
                assert!((mean - exact).abs() < 1e-3, "{share} of {size}: mean {mean}");
            }
        }
        assert_eq!(places(0.025, 100, 0.0), 3, "2.5 places: three half the time");
        assert_eq!(places(0.025, 100, 0.5), 2, "and two the other half");
        assert_eq!(places(1.7, 10, 0.0), 10);
        assert_eq!(places(-1.0, 10, 0.0), 0);
        assert_eq!(places(f64::NAN, 10, 0.0), 0);
    }

    /// Centred in equal stretches `[SPEC-XMR-040]`, and their share of a
    /// decayed draw follows `c / n` where the first place of each stretch
    /// would not: at 0.91 per rank one of 100 holds 0.1% centred, 9% first.
    #[test]
    fn christmas_is_spread_through_the_list_centred() {
        let place = |c: usize, n: usize| -> Vec<usize> {
            let out = interleave(vec![true; c], vec![false; n - c]);
            assert_eq!(out.len(), n);
            out.iter().enumerate().filter(|x| *x.1).map(|x| x.0).collect()
        };
        assert_eq!(place(50, 100), (0..50).map(|i| 2 * i + 1).collect::<Vec<_>>(), "every other");
        assert_eq!(place(25, 100), (0..25).map(|i| 4 * i + 2).collect::<Vec<_>>(), "one in four");
        assert_eq!(place(1, 100), vec![50]);
        assert_eq!(place(3, 10), vec![1, 5, 8]);
        assert_eq!(place(100, 100), (0..100).collect::<Vec<_>>());
        assert_eq!(place(0, 7), Vec::<usize>::new());
        let share = |c: usize| {
            let odds: f64 = place(c, 100).iter().map(|&k| 0.91f64.powi(k as i32)).sum();
            odds / (0..100).map(|k| 0.91f64.powi(k)).sum::<f64>()
        };
        assert!(share(1) < 0.002, "{}", share(1));
        for c in [10, 25, 50, 75, 90] {
            assert!((share(c) - c as f64 / 100.0).abs() < 0.03, "{c}: {}", share(c));
        }
        // Each keeps its own order.
        let out = interleave(vec![1001, 1003, 1005], (0..7).collect());
        assert_eq!(out, vec![0, 1001, 1, 2, 3, 1003, 4, 5, 1005, 6]);
    }

    /// Christmas passages are the odd numbers; a passage weighs its own
    /// number, so the lightest is the smallest; flow order is the number's.
    fn xmas(n: &u32) -> bool {
        n % 2 == 1
    }
    fn heavy(n: &u32) -> f64 {
        f64::from(*n)
    }
    fn by_number(a: &u32, b: &u32) -> Ordering {
        a.cmp(b)
    }
    fn from<'a>(moved: &'a [u32], fillers: &'a [u32]) -> Candidates<'a, u32> {
        Candidates { moved, fillers }
    }
    fn ids(out: &[(u32, Place)]) -> Vec<u32> {
        out.iter().map(|x| x.0).collect()
    }

    #[test]
    fn nothing_reserved_is_stage_c_unchanged() {
        let ranked: Vec<u32> = (0..150).rev().collect();
        let (out, t) = reserve(&ranked, 100, 0, xmas, heavy, by_number, from(&[201], &[1001, 1003]));
        assert_eq!(ids(&out), (50..150).rev().collect::<Vec<_>>(), "Stage C's order, not flow's or weight's");
        assert!(out.iter().all(|x| x.1 == Place::Flow));
        assert_eq!((t.listed, t.moved_up, t.fillers, t.backfilled), (0, 0, 0, 0));
    }

    /// Christmas already listed counts toward the places, and stays even
    /// when there is more of it than asked: 50 odd numbers among the first
    /// 100, ten places kept, nothing added and nothing taken out. Only the
    /// order changes: the 50 spread one in two.
    #[test]
    fn christmas_already_listed_counts_and_stays() {
        let ranked: Vec<u32> = (0..200).collect();
        let (out, t) = reserve(&ranked, 100, 10, xmas, heavy, by_number, from(&[201], &[1001]));
        assert_eq!((t.reserved, t.listed, t.moved_up, t.fillers, t.backfilled), (10, 50, 0, 0, 0));
        let mut sorted = ids(&out);
        sorted.sort_unstable();
        assert_eq!(sorted, (0..100).collect::<Vec<_>>());
        assert!(out.iter().all(|x| x.1 == Place::Flow));
        assert!(out.iter().skip(1).step_by(2).all(|x| xmas(&x.0)), "{:?}", ids(&out));
    }

    /// The places short are taken by those moved up, then by fillers, in
    /// the order given; the same number of others leave, the lightest
    /// first; and the two halves are interleaved, Christmas in flow order.
    #[test]
    fn moved_up_then_fillers_and_the_lightest_leave() {
        // 100 even numbers listed, none Christmas; 20 places kept.
        let ranked: Vec<u32> = (0..120).map(|n| n * 2).collect();
        let moved = [303, 301];
        let fillers: Vec<u32> = (0..30).map(|n| 1001 + n * 2).collect();
        let (out, t) = reserve(&ranked, 100, 20, xmas, heavy, by_number, from(&moved, &fillers));
        assert_eq!((t.listed, t.moved_up, t.fillers, t.backfilled), (0, 2, 18, 0));
        assert_eq!(out.len(), 100);
        let x: Vec<(u32, Place)> = out.iter().copied().filter(|p| xmas(&p.0)).collect();
        assert_eq!(x.len(), 20);
        assert_eq!(x[..3], [(301, Place::MovedUp), (303, Place::MovedUp), (1001, Place::Filler)]);
        assert_eq!(x.last(), Some(&(1035, Place::Filler)), "the first 18 fillers, and no more");
        // The 20 lightest of the listed 0..198 are gone: 0..38.
        let others: Vec<u32> = ids(&out).into_iter().filter(|n| !xmas(n)).collect();
        assert_eq!(others, (20..100).map(|n| n * 2).collect::<Vec<_>>(), "Stage C's order kept");
        for (i, k) in [2usize, 7, 12, 17, 22].into_iter().enumerate() {
            assert!(xmas(&out[k].0), "Christmas place {i} at rank {k}: {:?}", ids(&out));
        }
    }

    /// Of two others alike in weight, the lower in Stage C's order leaves.
    #[test]
    fn of_two_alike_the_lower_leaves() {
        let ranked: Vec<u32> = (0..100).map(|n| n * 2).collect();
        let (out, _) = reserve(&ranked, 100, 4, xmas, |_| 1.0, by_number, from(&[], &[1001, 1003, 1005, 1007]));
        let others: Vec<u32> = ids(&out).into_iter().filter(|n| !xmas(n)).collect();
        assert_eq!(others, (0..96).map(|n| n * 2).collect::<Vec<_>>());
    }

    /// When Christmas runs short, the places it cannot fill stay with the
    /// passages that held them `[SPEC-XMR-060]`: nothing is pulled from below.
    #[test]
    fn a_shortage_leaves_the_others_in_place() {
        let ranked: Vec<u32> = (0..150).map(|n| n * 2).collect();
        let (out, t) = reserve(&ranked, 100, 40, xmas, heavy, by_number, from(&[301], &[1001]));
        assert_eq!((t.moved_up, t.fillers, t.backfilled), (1, 1, 38));
        assert_eq!(out.len(), 100);
        assert!(ids(&out).iter().filter(|n| !xmas(n)).all(|n| *n >= 4 && *n < 200), "{:?}", ids(&out));
    }

    /// Fillers never take more than the reserved places, even when Stage C's
    /// list is shorter than the roulette's, and no other leaves to make room
    /// that was there. Their share of the draw is then larger than in a full
    /// list, and that is accepted: the shares of `[SPEC-XMR-040]` are the
    /// full catalogue's `[SPEC-XMR-042]`.
    #[test]
    fn a_short_pool_reserves_no_more_than_asked() {
        let ranked: Vec<u32> = (0..40).map(|n| n * 2).collect();
        let fillers: Vec<u32> = (0..50).map(|n| 1001 + n * 2).collect();
        let (out, t) = reserve(&ranked, 100, 10, xmas, heavy, by_number, from(&[], &fillers));
        assert_eq!(out.len(), 50, "all 40 of Stage C's, and 10 Christmas");
        assert_eq!((t.moved_up, t.fillers, t.backfilled), (0, 10, 0));
        // 95 listed, 10 kept, 4 already: six added, one must leave.
        let ranked: Vec<u32> = (0..95).map(|n| if n % 30 == 0 { n * 2 + 1 } else { n * 2 }).collect();
        let (out, t) = reserve(&ranked, 100, 10, xmas, heavy, by_number, from(&[], &fillers));
        assert_eq!((out.len(), t.listed, t.fillers), (100, 4, 6));
    }

    /// `fillers_wanted` is the number `reserve` places, given fillers enough,
    /// over lists longer and shorter than the roulette's, every share of it
    /// reserved, and any number to move up: one count, asked two ways.
    #[test]
    fn fillers_wanted_is_what_reserve_places() {
        let plenty: Vec<u32> = (0..200).map(|n| 1001 + n * 2).collect();
        let movable: Vec<u32> = (0..40).map(|n| 501 + n * 2).collect();
        for len in [0usize, 1, 30, 99, 100, 101, 150, 200] {
            for christmas_every in [1u32, 3, 7, 1000] {
                let ranked: Vec<u32> =
                    (0..len as u32).map(|n| if n % christmas_every == 0 { n * 2 + 1 } else { n * 2 }).collect();
                for reserved in [0usize, 1, 10, 50, 75, 99, 100, 140] {
                    for m in [0usize, 5, 40] {
                        let want = fillers_wanted(&ranked, 100, reserved, xmas, m);
                        let (_, t) =
                            reserve(&ranked, 100, reserved, xmas, heavy, by_number, from(&movable[..m], &plenty));
                        assert_eq!(want, t.fillers, "len {len}, every {christmas_every}, reserved {reserved}, {m}");
                    }
                }
            }
        }
    }

    /// Every place reserved: Christmas only, in flow order.
    #[test]
    fn christmas_day_is_all_christmas_when_there_is_enough() {
        let ranked: Vec<u32> = (0..200).collect();
        let moved: Vec<u32> = (100..200).filter(|n| n % 2 == 1).collect();
        let fillers: Vec<u32> = (0..60).map(|n| 1001 + n * 2).collect();
        let (out, t) = reserve(&ranked, 100, 100, xmas, heavy, by_number, from(&moved, &fillers));
        assert_eq!(out.len(), 100);
        assert!(out.iter().all(|x| xmas(&x.0)));
        assert_eq!(out[0], (1, Place::Flow));
        assert!(out.windows(2).all(|w| w[0].0 < w[1].0), "flow order");
        assert_eq!((t.listed, t.moved_up, t.fillers, t.backfilled), (50, 50, 0, 0));
    }
}
