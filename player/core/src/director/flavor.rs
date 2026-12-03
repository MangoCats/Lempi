//! Flavor distance `[SPEC005]` — how alike two passages sound.
//!
//! Partial data degrades rather than disqualifies `[REQ-PD-160]`: a passage
//! with 11 known characteristics stays selectable beside one with all 18,
//! because aggregation divides by what is actually known.
//!
//! A **characteristic** is one distribution (`danceability`, `genre_dortmund`);
//! a **dimension** is one class value within it, and the 18 have 71
//! `[ENT-CHAR-010]`. Distance is taken per characteristic, never over
//! dimensions as separate axes. The listener's own characteristics
//! (`user.christmas` …) are characteristics like any other and take part
//! whenever both vectors carry them `[SPEC-FD-112]`.
//!
//! Per characteristic the distance is **total variation**, `½·Σ|a−b|`, which
//! unifies binary and complex characteristics without a fudge factor: for K=2
//! it reduces exactly to `|Δp|`, for K≥3 it is the probability mass that must
//! move `[SPEC-FD-030]`. Aggregation divides each by its measured natural
//! scale `β_c`, weights by measured reliability `w_c`, and normalises by the
//! weight actually used `[SPEC-FD-040]`.
//!
//! Only characteristics **present in both** vectors take part. Partial vectors
//! are normal, and assuming a missing characteristic is zero would read
//! "unmeasured" as "maximally different" `[MFL-DIST-010]`.
//!
//! Vectors are stored flat with a presence bitmask rather than as maps: Stage B
//! weighs the whole library against every seed, so this runs tens of thousands
//! of times per selection and a `HashMap` lookup per class would dominate.

use std::collections::HashMap;

use crate::db::{DbError, QualifyingConn};

/// Classes must sum to 1.0 within this `[SPEC-FD-100]`.
const SUM_TOLERANCE: f64 = 1e-4;

/// Presence is a `u64` bitmask, so this is the ceiling on distinct
/// characteristics. AcousticBrainz supplies 18; the rest is headroom for
/// user-defined ones `[SPEC-FD-110]`.
pub const MAX_CHARACTERISTICS: usize = 64;

/// Defaults for a characteristic with no measured constants — user-defined
/// ones, which cannot be measured from AcousticBrainz submissions
/// `[SPEC-FD-110]`. `β` is estimated from the library instead; see
/// [`FlavorSchema::estimate_missing_beta`].
const DEFAULT_WEIGHT: f64 = 1.0;

/// The characteristics, their class layout, and their corpus constants.
///
/// Built once per library. `β_c` and `w_c` are corpus constants computed per
/// flavor source and stored, never recomputed per query `[SPEC-FD-090]`.
pub struct FlavorSchema {
    names: Vec<String>,
    index: HashMap<String, usize>,
    /// Class name → position within the characteristic's slice.
    class_index: Vec<HashMap<String, usize>>,
    /// Start of each characteristic's slice in the flat value vector.
    offset: Vec<usize>,
    width: Vec<usize>,
    beta: Vec<f64>,
    weight: Vec<f64>,
    total: usize,
    /// Where direction is measured from, and the three scales its score is
    /// put on `[SPEC-FDR-030]`. `None` where the library is too small to
    /// measure them; [`measure`] then falls back to distance.
    direction: Option<DirectionConstants>,
}

/// How Stage B and Stage C compare a candidate with what it is measured
/// against `[SPEC-FDR-010]`. A listener's switch; the Director keeps it.
///
/// **`Distance` is the Director as it was before SPEC085, exactly**: every
/// call [`measure`] makes in that mode is the [`distance`] call the code made
/// before, with the same arguments in the same order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Similarity {
    #[default]
    Distance,
    /// Distance, plus how far apart two songs point from the library's
    /// average, plus how much more or less distinctive one is.
    Direction,
}

impl Similarity {
    pub fn as_str(self) -> &'static str {
        match self {
            Similarity::Distance => "distance",
            Similarity::Direction => "direction",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "distance" => Some(Similarity::Distance),
            "direction" => Some(Similarity::Direction),
            _ => None,
        }
    }
}

/// Direction's largest share of the score `[SPEC-FDR-020]`, reached when the
/// shorter of the two lengths is the library's median length, and kept
/// beyond it. 0.75 since run 11: the same alignment as 0.5 in both stages, for
/// half the distance, with smooth transitions put ahead of variety (the
/// maintainer, 2026-12-02).
pub const DIRECTION_WEIGHT_CAP: f64 = 0.75;

/// The radial term's weight by default `[SPEC-FDR-020]`, against distance's
/// share. Set per run in a simulation (`set_direction_radial_weight`).
pub const DIRECTION_RADIAL_WEIGHT: f64 = 0.0;

/// The library constants direction is measured with `[SPEC-FDR-030]`.
#[derive(Clone, Debug)]
pub struct DirectionConstants {
    /// The library's mean flavor, class by class, each characteristic averaged
    /// over the subjects that carry it: the origin directions point from.
    mean: Vec<f64>,
    /// `w_c / β_c²` per characteristic, so a coordinate is weighted exactly
    /// as distance weighs it; zero where β is, as distance skips it.
    scale2: Vec<f64>,
    /// Medians over a fixed sample of pairs, which put the terms on one
    /// scale: distance, the angle, and `|r_a − r_b|`.
    pub distance_median: f64,
    pub angle_median_deg: f64,
    pub radial_median: f64,
    /// The median subject's length from the mean: where direction's weight
    /// reaches its cap.
    pub length_median: f64,
    pub pairs: usize,
    /// κ, the radial term's weight. [`DIRECTION_RADIAL_WEIGHT`] unless set.
    pub radial_weight: f64,
    /// Direction's largest share. [`DIRECTION_WEIGHT_CAP`] unless set.
    pub weight_cap: f64,
}

/// What direction mode compares, for one candidate against one reference --
/// a seed, or the queue tail.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DirectionTerms {
    /// [`distance`], unchanged.
    pub distance: f64,
    /// Degrees between the two, each measured from the library mean. `None`
    /// where either sits exactly on it over what they share: a direction
    /// from the origin is undefined at the origin.
    pub angle_deg: Option<f64>,
    /// Each one's length from the mean, over what the two share: how
    /// distinctive it is.
    pub reference_len: f64,
    pub candidate_len: f64,
}

impl DirectionTerms {
    /// How much more or less distinctive the candidate is.
    pub fn radial(&self) -> f64 {
        (self.candidate_len - self.reference_len).abs()
    }
    /// Direction's share `[SPEC-FDR-020]`: zero when either sits on the mean,
    /// rising with the shorter length to the cap at the median length.
    pub fn direction_weight(&self, dc: &DirectionConstants) -> f64 {
        let shorter = self.reference_len.min(self.candidate_len);
        dc.weight_cap * (shorter / dc.length_median).min(1.0)
    }
}

impl FlavorSchema {
    pub fn direction(&self) -> Option<&DirectionConstants> {
        self.direction.as_ref()
    }
    /// Set κ, for a simulation comparing radial weights. Nothing where
    /// there are no constants.
    pub fn set_direction_radial_weight(&mut self, k: f64) {
        if let Some(dc) = self.direction.as_mut() {
            dc.radial_weight = k;
        }
    }
    /// Set direction's largest share, for a simulation comparing caps.
    pub fn set_direction_weight_cap(&mut self, cap: f64) {
        if let Some(dc) = self.direction.as_mut() {
            dc.weight_cap = cap;
        }
    }
    pub fn characteristic_count(&self) -> usize {
        self.names.len()
    }
    pub fn name(&self, c: usize) -> &str {
        &self.names[c]
    }
    pub fn beta(&self, c: usize) -> f64 {
        self.beta[c]
    }
    pub fn weight(&self, c: usize) -> f64 {
        self.weight[c]
    }
    pub fn index_of(&self, name: &str) -> Option<usize> {
        self.index.get(name).copied()
    }
    /// How many classes this characteristic has. Two for `danceability`, ten
    /// for `genre_dortmund`.
    pub fn width(&self, c: usize) -> usize {
        self.width[c]
    }
    /// The name of one class, for saying what a vector *means* rather than
    /// what it measures `[SPEC-MPD-050]`.
    pub fn class_name(&self, c: usize, k: usize) -> Option<&str> {
        self.class_index[c]
            .iter()
            .find(|(_, &pos)| pos == k)
            .map(|(name, _)| name.as_str())
    }
}

/// One subject's flavor: a flat vector plus which characteristics are present.
#[derive(Clone, Debug, PartialEq)]
pub struct Flavor {
    values: Vec<f32>,
    present: u64,
}

impl Flavor {
    pub fn is_empty(&self) -> bool {
        self.present == 0
    }
    pub fn has(&self, c: usize) -> bool {
        c < MAX_CHARACTERISTICS && self.present & (1u64 << c) != 0
    }
    pub fn present_count(&self) -> u32 {
        self.present.count_ones()
    }

    /// The likeliest class of one characteristic, as `(class index, value)`.
    pub fn top_class(&self, schema: &FlavorSchema, c: usize) -> Option<(usize, f32)> {
        if !self.has(c) {
            return None;
        }
        let (start, w) = (schema.offset[c], schema.width(c));
        self.values
            .get(start..start + w)?
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|(k, v)| (k, *v))
    }

    /// A short human reading of this vector — `danceable · rock · male`.
    ///
    /// For publishing to clients that can show a string and nothing else
    /// `[SPEC-MPD-050]`. Only classes that actually won their characteristic
    /// appear: a ten-class genre whose best guess is 0.2 says nothing worth
    /// printing, and printing it anyway would dress a shrug as a finding.
    pub fn summary(&self, schema: &FlavorSchema, max_terms: usize) -> String {
        let mut terms: Vec<(f32, String)> = (0..schema.characteristic_count())
            .filter_map(|c| {
                let (k, v) = self.top_class(schema, c)?;
                if v < 0.5 {
                    return None;
                }
                Some((v, schema.class_name(c, k)?.replace('_', " ")))
            })
            .collect();
        terms.sort_by(|a, b| b.0.total_cmp(&a.0));
        terms.truncate(max_terms);
        terms.into_iter().map(|(_, n)| n).collect::<Vec<_>>().join(" · ")
    }
}

/// The weighted mean of several vectors — a Taste centroid `[SPEC-DIR-150]`.
///
/// Averaging distributions class-by-class yields a distribution, so a centroid
/// is an ordinary flavor vector and takes part in [`distance`] unchanged. A
/// characteristic is present if **any** member has it, and averages only over
/// those that do: a member missing a characteristic should not drag it toward
/// zero, which would read "unmeasured" as "none of this".
pub fn centroid(schema: &FlavorSchema, members: &[(&Flavor, f64)]) -> Option<Flavor> {
    if members.is_empty() {
        return None;
    }
    let mut values = vec![0.0f32; schema.total];
    let mut present = 0u64;
    for c in 0..schema.names.len() {
        let (o, w) = (schema.offset[c], schema.width[c]);
        let mut total = 0.0f64;
        let mut acc = vec![0.0f64; w];
        for (f, weight) in members {
            if !f.has(c) || *weight <= 0.0 {
                continue;
            }
            for (k, a) in acc.iter_mut().enumerate() {
                *a += f.values[o + k] as f64 * weight;
            }
            total += weight;
        }
        if total <= 0.0 {
            continue;
        }
        for k in 0..w {
            values[o + k] = (acc[k] / total) as f32;
        }
        present |= 1u64 << c;
    }
    if present == 0 {
        return None;
    }
    Some(Flavor { values, present })
}

/// Total variation between one characteristic of two vectors.
///
/// `½·Σ|a−b|`, bounded [0,1]. For K=2 this is exactly `|Δp|` — the binary case
/// counted once rather than twice `[SPEC-FD-020]`.
fn total_variation(a: &[f32], b: &[f32]) -> f64 {
    let mut sum = 0.0f64;
    for (x, y) in a.iter().zip(b.iter()) {
        sum += (*x as f64 - *y as f64).abs();
    }
    sum * 0.5
}

/// Aggregate distance `[SPEC-FD-040]`.
///
/// `None` when the vectors share no characteristic: they are not comparable,
/// which is a different statement from "maximally distant" and must not be
/// silently turned into one.
pub fn distance(schema: &FlavorSchema, a: &Flavor, b: &Flavor) -> Option<f64> {
    let shared = a.present & b.present;
    if shared == 0 {
        return None;
    }
    let mut num = 0.0f64;
    let mut den = 0.0f64;
    let mut bits = shared;
    while bits != 0 {
        let c = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        let (o, w) = (schema.offset[c], schema.width[c]);
        let tv = total_variation(&a.values[o..o + w], &b.values[o..o + w]);
        let beta = schema.beta[c];
        if beta <= 0.0 {
            continue;
        }
        let wc = schema.weight[c];
        num += wc * (tv / beta);
        den += wc;
    }
    if den <= 0.0 {
        return None;
    }
    Some(num / den)
}

/// The similarity measure the Director shapes and orders by
/// `[SPEC-FDR-010]`: smaller is more alike, `None` where the two cannot be
/// compared at all.
///
/// In `Distance` mode this **is** `distance(schema, candidate, reference)`,
/// which is the argument order every caller used before it existed.
pub fn measure(schema: &FlavorSchema, sim: Similarity, candidate: &Flavor, reference: &Flavor) -> Option<f64> {
    match sim {
        Similarity::Distance => distance(schema, candidate, reference),
        Similarity::Direction => direction_score(schema, reference, candidate),
    }
}

/// `(1−w)·D/D̃ + w·θ/θ̃ + κ·|Δr|/R̃` `[SPEC-FDR-020]`, with
/// `w = 0.5·min(1, min(r_ref, r_cand)/r̃)`. Where either sits on the mean, `w`
/// is zero and so is the angle's part: distance alone, as the maintainer set
/// it. Without the library constants it is distance itself, unscaled.
pub fn direction_score(schema: &FlavorSchema, reference: &Flavor, candidate: &Flavor) -> Option<f64> {
    let Some(dc) = schema.direction.as_ref() else {
        return distance(schema, candidate, reference);
    };
    let t = terms_with(schema, dc, reference, candidate)?;
    let w = t.direction_weight(dc);
    Some(
        (1.0 - w) * t.distance / dc.distance_median
            + t.angle_deg.map_or(0.0, |a| w * a / dc.angle_median_deg)
            + dc.radial_weight * t.radial() / dc.radial_median,
    )
}

/// The terms of [`direction_score`], for the record and for tests. `None`
/// where distance is: no shared characteristic.
pub fn direction_terms(schema: &FlavorSchema, reference: &Flavor, candidate: &Flavor) -> Option<DirectionTerms> {
    match schema.direction.as_ref() {
        Some(dc) => terms_with(schema, dc, reference, candidate),
        None => Some(DirectionTerms {
            distance: distance(schema, candidate, reference)?,
            angle_deg: None,
            reference_len: 0.0,
            candidate_len: 0.0,
        }),
    }
}

/// Over shared characteristics only, as distance is `[MFL-DIST-010]`: both
/// lengths are taken over what the two share, so a partial vector is not
/// read as a short one.
fn terms_with(
    schema: &FlavorSchema,
    dc: &DirectionConstants,
    reference: &Flavor,
    candidate: &Flavor,
) -> Option<DirectionTerms> {
    let d = distance(schema, candidate, reference)?;
    let (mut dot, mut nc, mut nr) = (0.0f64, 0.0f64, 0.0f64);
    let mut bits = reference.present & candidate.present;
    while bits != 0 {
        let c = bits.trailing_zeros() as usize;
        bits &= bits - 1;
        let s2 = dc.scale2[c];
        if s2 <= 0.0 {
            continue;
        }
        let o = schema.offset[c];
        let (mut cd, mut cc, mut cr) = (0.0f64, 0.0f64, 0.0f64);
        for k in o..o + schema.width[c] {
            let x = candidate.values[k] as f64 - dc.mean[k];
            let y = reference.values[k] as f64 - dc.mean[k];
            cd += x * y;
            cc += x * x;
            cr += y * y;
        }
        dot += s2 * cd;
        nc += s2 * cc;
        nr += s2 * cr;
    }
    let angle_deg =
        (nc > 0.0 && nr > 0.0).then(|| (dot / (nc * nr).sqrt()).clamp(-1.0, 1.0).acos().to_degrees());
    Some(DirectionTerms { distance: d, angle_deg, reference_len: nr.sqrt(), candidate_len: nc.sqrt() })
}

fn median(mut v: Vec<f64>) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(f64::total_cmp);
    Some(v[v.len() / 2])
}

/// Every subject's flavor, plus the schema they share.
pub struct FlavorIndex {
    pub schema: FlavorSchema,
    by_subject: HashMap<String, Flavor>,
    /// Characteristics whose classes did not sum to 1.0 `[SPEC-FD-100]`.
    pub malformed: usize,
}

impl FlavorIndex {
    pub fn get(&self, mbid: &str) -> Option<&Flavor> {
        self.by_subject.get(mbid)
    }
    pub fn len(&self) -> usize {
        self.by_subject.len()
    }
    pub fn is_empty(&self) -> bool {
        self.by_subject.is_empty()
    }
    /// Every subject that has any flavor.
    pub fn subjects(&self) -> impl Iterator<Item = &String> {
        self.by_subject.keys()
    }
    pub fn distance(&self, a: &str, b: &str) -> Option<f64> {
        distance(&self.schema, self.get(a)?, self.get(b)?)
    }

    /// Load the library's flavor `[SPEC-FD-090]`.
    ///
    /// Absent tables are not an error — a library with no flavor simply cannot
    /// be shaped by character, and the Director falls back to frequency alone.
    pub fn load(conn: &QualifyingConn) -> Result<Self, DbError> {
        let mut constants: HashMap<String, (f64, f64)> = HashMap::new();
        if let Ok(mut stmt) =
            conn.prepare("SELECT characteristic, beta, reliability FROM flavor_constants")
        {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, f64>(2)?))
            }) {
                for (c, b, w) in rows.flatten() {
                    constants.insert(c, (b, w));
                }
            }
        }

        // First pass: discover the characteristics and classes actually
        // present. The schema is built from the DATA, not from the constants
        // table, so a characteristic with constants but no values -- as the six
        // complex ones are until Vipunen extracts them -- simply does not appear.
        let mut rows: Vec<(String, String, String, f64)> = Vec::new();
        let Ok(mut stmt) = conn.prepare(
            "SELECT subject_id, characteristic, class, value FROM __LIB__.flavor \
             WHERE subject_kind = 'recording'",
        ) else {
            return Ok(Self::empty());
        };
        if let Ok(iter) = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, f64>(3)?,
            ))
        }) {
            rows.extend(iter.flatten());
        }
        drop(stmt);
        if rows.is_empty() {
            return Ok(Self::empty());
        }

        let mut names: Vec<String> = Vec::new();
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut classes: Vec<Vec<String>> = Vec::new();
        for (_, ch, cl, _) in &rows {
            let c = *index.entry(ch.clone()).or_insert_with(|| {
                names.push(ch.clone());
                classes.push(Vec::new());
                names.len() - 1
            });
            if c < MAX_CHARACTERISTICS && !classes[c].iter().any(|x| x == cl) {
                classes[c].push(cl.clone());
            }
        }
        // Beyond the bitmask width there is no room to record presence, and a
        // characteristic that cannot be marked present would silently never
        // take part. Dropping the excess is visible; half-loading is not.
        names.truncate(MAX_CHARACTERISTICS);
        classes.truncate(MAX_CHARACTERISTICS);
        index.retain(|_, v| *v < MAX_CHARACTERISTICS);

        // Class order is sorted so the layout is stable across runs -- a
        // distance that depended on row order would be irreproducible.
        for cl in classes.iter_mut() {
            cl.sort();
        }

        let mut offset = Vec::with_capacity(names.len());
        let mut width = Vec::with_capacity(names.len());
        let mut total = 0usize;
        for cl in &classes {
            offset.push(total);
            width.push(cl.len());
            total += cl.len();
        }
        let class_index: Vec<HashMap<String, usize>> = classes
            .iter()
            .map(|cl| cl.iter().enumerate().map(|(i, n)| (n.clone(), i)).collect())
            .collect();

        let beta: Vec<f64> = names
            .iter()
            .map(|n| constants.get(n).map(|c| c.0).unwrap_or(0.0))
            .collect();
        let weight: Vec<f64> = names
            .iter()
            .map(|n| constants.get(n).map(|c| c.1).unwrap_or(DEFAULT_WEIGHT))
            .collect();

        let mut schema =
            FlavorSchema { names, index, class_index, offset, width, beta, weight, total, direction: None };

        // Second pass: fill the vectors.
        let mut by_subject: HashMap<String, Flavor> = HashMap::new();
        for (subject, ch, cl, v) in &rows {
            let Some(&c) = schema.index.get(ch) else { continue };
            let Some(&k) = schema.class_index[c].get(cl) else { continue };
            let f = by_subject.entry(subject.clone()).or_insert_with(|| Flavor {
                values: vec![0.0; schema.total],
                present: 0,
            });
            f.values[schema.offset[c] + k] = *v as f32;
            f.present |= 1u64 << c;
        }

        // Validate, then drop what does not sum to 1.0. A characteristic that
        // is not a distribution is not a distribution, and letting it through
        // would quietly bias every distance it takes part in [SPEC-FD-100].
        let mut malformed = 0usize;
        for f in by_subject.values_mut() {
            let mut bits = f.present;
            while bits != 0 {
                let c = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                let (o, w) = (schema.offset[c], schema.width[c]);
                let sum: f64 = f.values[o..o + w].iter().map(|x| *x as f64).sum();
                if (sum - 1.0).abs() > SUM_TOLERANCE {
                    malformed += 1;
                    f.present &= !(1u64 << c);
                }
            }
        }

        schema.estimate_missing_beta(&by_subject);
        // After β, which it scales by: a characteristic whose β was only now
        // estimated must be weighed by that estimate.
        schema.direction = schema.measure_direction(&by_subject);
        Ok(Self { schema, by_subject, malformed })
    }

    fn empty() -> Self {
        Self {
            schema: FlavorSchema {
                names: Vec::new(),
                index: HashMap::new(),
                class_index: Vec::new(),
                offset: Vec::new(),
                width: Vec::new(),
                beta: Vec::new(),
                weight: Vec::new(),
                total: 0,
                direction: None,
            },
            by_subject: HashMap::new(),
            malformed: 0,
        }
    }
}

impl FlavorSchema {
    /// `β_c` for characteristics with no measured constant — user-defined ones
    /// `[SPEC-FD-110]` — is the observed mean between-recording total
    /// variation, estimated from a bounded sample of pairs.
    ///
    /// Sampled rather than exhaustive: the full computation is O(n²) over
    /// thousands of subjects for a constant whose third decimal place changes
    /// nothing. A characteristic that never varies gets β = 0 and is skipped by
    /// [`distance`] rather than dividing by zero.
    fn estimate_missing_beta(&mut self, subjects: &HashMap<String, Flavor>) {
        const PAIRS: usize = 4_000;
        let missing: Vec<usize> = (0..self.names.len()).filter(|c| self.beta[*c] <= 0.0).collect();
        if missing.is_empty() || subjects.len() < 2 {
            return;
        }
        let all: Vec<&Flavor> = subjects.values().collect();
        for c in missing {
            // Sample only among subjects that HAVE the characteristic. A
            // user-defined one may sit on a few dozen recordings out of
            // thousands, and drawing pairs from the whole library would almost
            // never find two that share it -- yielding no estimate at all.
            let held: Vec<&&Flavor> = all.iter().filter(|f| f.has(c)).collect();
            if held.len() < 2 {
                self.beta[c] = 0.0;
                continue;
            }
            // A fixed stride rather than a random walk: reproducible, and no
            // RNG to thread through a constant that must be identical each run.
            let stride = (held.len() / 7).max(1);
            let (o, w) = (self.offset[c], self.width[c]);
            let (mut sum, mut n) = (0.0f64, 0usize);
            let mut i = 0usize;
            while n < PAIRS && i < held.len() {
                let j = (i + stride) % held.len();
                if i != j {
                    sum += total_variation(&held[i].values[o..o + w], &held[j].values[o..o + w]);
                    n += 1;
                }
                i += 1;
            }
            // Zero is a real answer, not a failure: a characteristic that never
            // varies among those carrying it cannot discriminate between them,
            // and distance() skips it rather than dividing by zero.
            self.beta[c] = if n > 0 { sum / n as f64 } else { 0.0 };
        }
    }

    /// The library mean and the three medians `[SPEC-FDR-030]`, measured
    /// once per load.
    ///
    /// **Deterministic, unlike a walk of the map**: subjects are taken in
    /// MBID order, so the mean is summed in one order and the pairs are the
    /// same pairs on every load of the same library. A constant that moved
    /// between two loads of one library would make a simulation
    /// irreproducible `[GDE-SIM-015]`.
    ///
    /// Sampled pairs, as β is, for the same reason: a median's third decimal
    /// is not worth an O(n²) pass. `None` with fewer than two subjects, or
    /// where a median comes out zero and could not scale anything.
    fn measure_direction(&self, subjects: &HashMap<String, Flavor>) -> Option<DirectionConstants> {
        const PAIRS: usize = 4_000;
        let mut keys: Vec<&String> = subjects.keys().collect();
        keys.sort_unstable();
        let all: Vec<&Flavor> = keys.iter().map(|k| &subjects[*k]).collect();
        let n = all.len();
        if n < 2 {
            return None;
        }
        let mut acc = vec![0.0f64; self.total];
        let mut held = vec![0usize; self.names.len()];
        for f in &all {
            let mut bits = f.present;
            while bits != 0 {
                let c = bits.trailing_zeros() as usize;
                bits &= bits - 1;
                held[c] += 1;
                let span = self.offset[c]..self.offset[c] + self.width[c];
                for (a, v) in acc[span.clone()].iter_mut().zip(&f.values[span]) {
                    *a += *v as f64;
                }
            }
        }
        let mut mean = acc;
        for c in 0..self.names.len() {
            for m in &mut mean[self.offset[c]..self.offset[c] + self.width[c]] {
                *m = if held[c] > 0 { *m / held[c] as f64 } else { 0.0 };
            }
        }
        let scale2: Vec<f64> = (0..self.names.len())
            .map(|c| if self.beta[c] > 0.0 { self.weight[c] / (self.beta[c] * self.beta[c]) } else { 0.0 })
            .collect();
        // Each subject's own length from the mean, over what it carries.
        let lengths: Vec<f64> = all
            .iter()
            .map(|f| {
                let mut sum = 0.0f64;
                let mut bits = f.present;
                while bits != 0 {
                    let c = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    let o = self.offset[c];
                    let sq: f64 = (o..o + self.width[c]).map(|k| (f.values[k] as f64 - mean[k]).powi(2)).sum();
                    sum += scale2[c] * sq;
                }
                sum.sqrt()
            })
            .collect();
        let mut dc = DirectionConstants {
            mean,
            scale2,
            distance_median: 1.0,
            angle_median_deg: 1.0,
            radial_median: 1.0,
            length_median: median(lengths)?,
            pairs: 0,
            radial_weight: DIRECTION_RADIAL_WEIGHT,
            weight_cap: DIRECTION_WEIGHT_CAP,
        };
        let (mut ds, mut angles, mut radials) = (Vec::new(), Vec::new(), Vec::new());
        for k in 0..PAIRS {
            // Spread across the whole sorted list, and never a subject with
            // itself: the offset is 1..=n-1.
            let i = if n >= PAIRS { k * n / PAIRS } else { k % n };
            let j = (i + 1 + (k * 7_919) % (n - 1)) % n;
            let Some(t) = terms_with(self, &dc, all[i], all[j]) else { continue };
            ds.push(t.distance);
            angles.extend(t.angle_deg);
            radials.push(t.radial());
        }
        dc.pairs = ds.len();
        dc.distance_median = median(ds)?;
        dc.angle_median_deg = median(angles)?;
        dc.radial_median = median(radials)?;
        (dc.distance_median > 0.0 && dc.angle_median_deg > 0.0 && dc.radial_median > 0.0 && dc.length_median > 0.0)
            .then_some(dc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    // Only the fixtures open a bare connection; the module itself works
    // through `QualifyingConn`. Imported here rather than at file scope so a
    // non-test build does not carry an unused import.
    use rusqlite::Connection;

    fn fixture() -> QualifyingConn {
        let c = QualifyingConn::wrap_unsplit(Connection::open_in_memory().unwrap());
        c.execute_batch(
            "CREATE TABLE flavor (subject_kind TEXT, subject_id TEXT, characteristic TEXT,
                 class TEXT, value REAL, source TEXT, accuracy REAL);
             CREATE TABLE flavor_constants (characteristic TEXT PRIMARY KEY, beta REAL,
                 reliability REAL, measured_on TEXT, measured_at TEXT);
             INSERT INTO flavor_constants VALUES ('mood_happy', 0.2867, 0.568, 'lib', 't');
             INSERT INTO flavor_constants VALUES ('genre_x', 0.5000, 0.700, 'lib', 't');",
        )
        .unwrap();
        c
    }

    fn add(c: &Connection, subject: &str, ch: &str, vals: &[(&str, f64)]) {
        for (cl, v) in vals {
            c.execute(
                "INSERT INTO flavor VALUES ('recording',?1,?2,?3,?4,'test',NULL)",
                rusqlite::params![subject, ch, cl, v],
            )
            .unwrap();
        }
    }

    /// For a binary characteristic total variation must equal |Δp| exactly --
    /// not 2|Δp|, which is what raw Euclidean over both classes gives
    /// [SPEC-FD-020].
    #[test]
    fn binary_total_variation_is_the_probability_difference() {
        let a = [0.8f32, 0.2];
        let b = [0.3f32, 0.7];
        // 1e-6, not 1e-9: values are stored f32 to keep the library's vectors
        // small, and 0.8f32 - 0.3f32 lands about 1e-8 from the exact answer.
        assert!((total_variation(&a, &b) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn total_variation_is_bounded_symmetric_and_zero_on_identity() {
        let a = [1.0f32, 0.0, 0.0];
        let b = [0.0f32, 0.0, 1.0];
        assert!((total_variation(&a, &b) - 1.0).abs() < 1e-9, "disjoint distributions are 1.0");
        assert_eq!(total_variation(&a, &b), total_variation(&b, &a));
        assert_eq!(total_variation(&a, &a), 0.0);
    }

    #[test]
    fn a_characteristic_is_scaled_by_beta_and_weighted_by_reliability() {
        let c = fixture();
        add(&c, "a", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        add(&c, "b", "mood_happy", &[("happy", 0.0), ("not_happy", 1.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        // one characteristic: weights cancel, leaving TV/beta = 1.0 / 0.2867
        let d = idx.distance("a", "b").unwrap();
        assert!((d - 1.0 / 0.2867).abs() < 1e-6, "distance {d}");
    }

    /// Only characteristics present in BOTH take part. A missing one must not
    /// be read as zero, which would say "unmeasured" means "identical"
    /// [SPEC-FD-040].
    #[test]
    fn only_shared_characteristics_take_part() {
        let c = fixture();
        add(&c, "a", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        add(&c, "a", "genre_x", &[("p", 1.0), ("q", 0.0)]);
        add(&c, "b", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        // identical on the only shared characteristic
        assert_eq!(idx.distance("a", "b").unwrap(), 0.0);
        assert_eq!(idx.get("a").unwrap().present_count(), 2);
        assert_eq!(idx.get("b").unwrap().present_count(), 1);
    }

    #[test]
    fn vectors_sharing_nothing_are_not_comparable() {
        let c = fixture();
        add(&c, "a", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        add(&c, "b", "genre_x", &[("p", 1.0), ("q", 0.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        assert!(idx.distance("a", "b").is_none(), "no shared characteristic is None, not 0.0");
    }

    /// Normalising by the weight actually used keeps distances comparable
    /// between pairs that share different characteristics.
    #[test]
    fn distance_is_comparable_across_differing_overlaps() {
        let c = fixture();
        // a and b share both; a and d share only mood_happy. Same per-
        // characteristic difference, so the aggregate must match.
        add(&c, "a", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        add(&c, "a", "genre_x", &[("p", 1.0), ("q", 0.0)]);
        add(&c, "b", "mood_happy", &[("happy", 0.5), ("not_happy", 0.5)]);
        add(&c, "b", "genre_x", &[("p", 0.5), ("q", 0.5)]);
        add(&c, "d", "mood_happy", &[("happy", 0.5), ("not_happy", 0.5)]);
        let idx = FlavorIndex::load(&c).unwrap();
        let ab = idx.distance("a", "b").unwrap();
        let ad = idx.distance("a", "d").unwrap();
        // both are a weighted mean of per-characteristic terms; the mood term
        // is identical in each, so ad equals the mood term alone
        assert!((ad - 0.5 / 0.2867).abs() < 1e-6, "ad {ad}");
        assert!(ab > 0.0 && ab < ad, "sharing a wider-scaled characteristic pulls the mean down");
    }

    /// A characteristic whose classes do not sum to 1.0 is not a distribution
    /// and must not quietly bias every distance it appears in.
    #[test]
    fn malformed_characteristics_are_dropped_and_counted() {
        let c = fixture();
        add(&c, "a", "mood_happy", &[("happy", 0.7), ("not_happy", 0.7)]); // sums to 1.4
        add(&c, "a", "genre_x", &[("p", 1.0), ("q", 0.0)]);
        add(&c, "b", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        add(&c, "b", "genre_x", &[("p", 1.0), ("q", 0.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        assert_eq!(idx.malformed, 1);
        assert!(!idx.get("a").unwrap().has(idx.schema.index_of("mood_happy").unwrap()));
        // genre_x survives and is identical, so the pair is distance zero
        assert_eq!(idx.distance("a", "b").unwrap(), 0.0);
    }

    /// A user-defined characteristic has no measured constants, so beta is
    /// estimated from the library and reliability defaults to 1.0
    /// [SPEC-FD-110].
    #[test]
    fn user_characteristics_get_an_estimated_scale() {
        let c = fixture();
        for i in 0..20 {
            let v = if i % 2 == 0 { 1.0 } else { 0.0 };
            add(&c, &format!("s{i}"), "user.x", &[("yes", v), ("no", 1.0 - v)]);
        }
        let idx = FlavorIndex::load(&c).unwrap();
        let ci = idx.schema.index_of("user.x").unwrap();
        assert_eq!(idx.schema.weight(ci), DEFAULT_WEIGHT);
        assert!(idx.schema.beta(ci) > 0.0, "beta must be estimated, not left at zero");
        assert!(idx.schema.beta(ci) <= 1.0);
    }

    /// A characteristic with constants but NO data must simply not appear --
    /// the six complex ones are in this state until Vipunen extracts them.
    #[test]
    fn constants_without_data_create_no_characteristic() {
        let c = fixture();
        add(&c, "a", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        assert_eq!(idx.schema.characteristic_count(), 1);
        assert!(idx.schema.index_of("genre_x").is_none(), "constants alone are not a dimension");
    }

    #[test]
    fn an_absent_flavor_table_is_not_an_error() {
        let c = QualifyingConn::wrap_unsplit(Connection::open_in_memory().unwrap());
        let idx = FlavorIndex::load(&c).unwrap();
        assert!(idx.is_empty());
        assert_eq!(idx.schema.characteristic_count(), 0);
    }

    /// Class order must not depend on the order rows came back, or a distance
    /// would differ between runs.
    #[test]
    fn class_layout_is_stable_regardless_of_row_order() {
        let mk = |reversed: bool| {
            let c = fixture();
            let v = [("happy", 0.25), ("not_happy", 0.75)];
            let mut v = v.to_vec();
            if reversed {
                v.reverse();
            }
            add(&c, "a", "mood_happy", &v);
            add(&c, "b", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
            FlavorIndex::load(&c).unwrap().distance("a", "b").unwrap()
        };
        assert!((mk(false) - mk(true)).abs() < 1e-12);
    }

    /// A library along two binary characteristics, for direction: `s{i}`
    /// sits at (happy, x) = (h_i, x_i).
    fn plane(points: &[(f64, f64)]) -> FlavorIndex {
        let c = fixture();
        for (i, (h, x)) in points.iter().enumerate() {
            add(&c, &format!("s{i}"), "mood_happy", &[("happy", *h), ("not_happy", 1.0 - h)]);
            add(&c, &format!("s{i}"), "genre_x", &[("p", *x), ("q", 1.0 - x)]);
        }
        FlavorIndex::load(&c).unwrap()
    }

    /// `[SPEC-FDR-010]`: in Distance mode `measure` is `distance`, to the
    /// bit, for every pair -- the guarantee that switching nothing changes
    /// nothing.
    #[test]
    fn distance_mode_is_distance_exactly() {
        let idx = plane(&[(0.1, 0.9), (0.4, 0.3), (0.7, 0.6), (0.95, 0.05), (0.5, 0.5)]);
        for a in 0..5 {
            for b in 0..5 {
                let (fa, fb) = (idx.get(&format!("s{a}")).unwrap(), idx.get(&format!("s{b}")).unwrap());
                assert_eq!(
                    measure(&idx.schema, Similarity::Distance, fa, fb).map(f64::to_bits),
                    distance(&idx.schema, fa, fb).map(f64::to_bits),
                );
            }
        }
    }

    /// The constants are measured from the library, and are the same on
    /// every load of it, whatever order the map walks in.
    #[test]
    fn direction_constants_are_measured_and_reproducible() {
        let pts: Vec<(f64, f64)> = (0..40).map(|i| ((i % 7) as f64 / 6.0, (i % 5) as f64 / 4.0)).collect();
        let a = plane(&pts);
        let b = plane(&pts);
        let (da, db) = (a.schema.direction().unwrap(), b.schema.direction().unwrap());
        assert!(da.distance_median > 0.0 && da.angle_median_deg > 0.0 && da.radial_median > 0.0);
        assert_eq!(da.distance_median.to_bits(), db.distance_median.to_bits());
        assert_eq!(da.angle_median_deg.to_bits(), db.angle_median_deg.to_bits());
        assert_eq!(da.radial_median.to_bits(), db.radial_median.to_bits());
        assert!(da.pairs > 0);
    }

    /// What direction adds `[SPEC-FDR-020]`: two candidates the same distance
    /// from a reference, one a stronger version of it and one off to the
    /// side, have different angles -- and the stronger one's difference is
    /// radial.
    #[test]
    fn the_angle_separates_more_of_the_same_from_something_else() {
        // The mean of these is (0.5, 0.5). The reference points along +happy
        // from it; "stronger" goes further along +happy, "aside" moves the
        // same distance along +x.
        let idx = plane(&[(0.6, 0.5), (0.8, 0.5), (0.6, 0.7), (0.4, 0.5), (0.4, 0.3), (0.6, 0.5)]);
        let s = &idx.schema;
        let mean_h = s.direction().unwrap().mean[s.offset[s.index_of("mood_happy").unwrap()]];
        assert!((mean_h - 0.5667).abs() < 1e-3, "mean happy {mean_h}");
        let reference = idx.get("s0").unwrap();
        let stronger = idx.get("s1").unwrap();
        let aside = idx.get("s2").unwrap();
        let t_s = direction_terms(s, reference, stronger).unwrap();
        let t_a = direction_terms(s, reference, aside).unwrap();
        assert!(t_s.angle_deg.unwrap() < t_a.angle_deg.unwrap(), "{t_s:?} vs {t_a:?}");
        assert!(t_s.radial() > 0.0 && t_s.candidate_len > t_s.reference_len);
        // identical vectors: no distance, no angle, no radial change
        let same = direction_terms(s, reference, idx.get("s5").unwrap()).unwrap();
        assert_eq!(same.distance, 0.0);
        // acos near 1 is steep, so "zero" is a small angle, not 0.0 exactly
        assert!(same.angle_deg.unwrap() < 1e-3 && same.radial() < 1e-12, "{same:?}");
        assert!(direction_score(s, reference, idx.get("s5").unwrap()).unwrap() < 1e-4);
    }

    /// The maintainer's weighting `[SPEC-FDR-020]`: direction's share is zero
    /// when either sits on the mean, half the cap at half the median length,
    /// and the cap from the median length up -- whichever of the two is
    /// shorter decides.
    #[test]
    fn direction_weight_follows_the_shorter_length_and_is_capped() {
        let pts: Vec<(f64, f64)> = (0..40).map(|i| ((i % 7) as f64 / 6.0, (i % 5) as f64 / 4.0)).collect();
        let idx = plane(&pts);
        let dc = idx.schema.direction().unwrap();
        let m = dc.length_median;
        let w = |a: f64, b: f64| {
            DirectionTerms { distance: 0.0, angle_deg: None, reference_len: a, candidate_len: b }.direction_weight(dc)
        };
        assert_eq!(w(0.0, 3.0 * m), 0.0, "either on the mean: distance alone");
        assert_eq!(w(3.0 * m, 0.0), 0.0);
        assert!((w(0.5 * m, 2.0 * m) - 0.5 * DIRECTION_WEIGHT_CAP).abs() < 1e-12, "half the median: half the cap");
        assert!((w(m, m) - DIRECTION_WEIGHT_CAP).abs() < 1e-12);
        assert!((w(5.0 * m, 9.0 * m) - DIRECTION_WEIGHT_CAP).abs() < 1e-12, "capped beyond");
    }

    /// With κ at zero, a reference on the mean is ranked by distance alone,
    /// scaled; κ is the simulation's to set.
    #[test]
    fn a_reference_on_the_mean_ranks_by_distance_alone() {
        // symmetric about (0.5, 0.5), which s0 sits on exactly
        let pts = [(0.5, 0.5), (0.9, 0.5), (0.1, 0.5), (0.5, 0.8), (0.5, 0.2), (0.7, 0.7), (0.3, 0.3)];
        let mut idx = plane(&pts);
        let dc = idx.schema.direction().unwrap().clone();
        let centre = idx.get("s0").unwrap();
        for i in 1..pts.len() {
            let f = idx.get(&format!("s{i}")).unwrap();
            let s = direction_score(&idx.schema, centre, f).unwrap();
            let d = distance(&idx.schema, f, centre).unwrap();
            // 1e-6: values are f32, so the mean sits ~1e-9 off the centre
            // and w is a few billionths, not zero
            assert!((s - d / dc.distance_median).abs() < 1e-6, "s{i}: {s} against {d}");
        }
        idx.schema.set_direction_radial_weight(0.3);
        assert_eq!(idx.schema.direction().unwrap().radial_weight, 0.3);
    }

    /// Comparable exactly where distance is: nothing shared is `None` in
    /// both modes, never a large number.
    #[test]
    fn direction_is_not_comparable_where_distance_is_not() {
        let c = fixture();
        for i in 0..4 {
            add(&c, &format!("m{i}"), "mood_happy", &[("happy", i as f64 / 3.0), ("not_happy", 1.0 - i as f64 / 3.0)]);
        }
        add(&c, "g", "genre_x", &[("p", 1.0), ("q", 0.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        let (a, g) = (idx.get("m0").unwrap(), idx.get("g").unwrap());
        assert!(measure(&idx.schema, Similarity::Direction, a, g).is_none());
        assert!(measure(&idx.schema, Similarity::Distance, a, g).is_none());
    }

    /// A library too small to measure direction from falls back to distance
    /// itself, and an empty one has no constants at all.
    #[test]
    fn without_constants_direction_is_distance() {
        let c = fixture();
        add(&c, "a", "mood_happy", &[("happy", 1.0), ("not_happy", 0.0)]);
        let idx = FlavorIndex::load(&c).unwrap();
        assert!(idx.schema.direction().is_none());
        let a = idx.get("a").unwrap();
        assert_eq!(direction_score(&idx.schema, a, a), distance(&idx.schema, a, a));
        assert!(FlavorIndex::empty().schema.direction().is_none());
    }
}
