//! The filters that pass an equalizer's curve through its points: a point's
//! gain is the level of the summed curve at its frequency, not the gain of
//! its own filter, so neighbors do not add. Each point runs one section,
//! whose gain a damped Newton solve on the true digital responses finds
//! (after Välimäki and Liski's accurate cascade graphic equalizer, solved
//! exactly at the points instead of by least squares).
//!
//! The lowest point runs as a low shelf with its corner an octave above it,
//! the highest as a high shelf with its corner an octave below: each point
//! sits on its shelf's plateau, and the curve stays level beyond it.

use crate::parametric::{Band, Kind};
use big_bass::biquad::Angle;

/// The most a section boosts or cuts, in dB.
pub const SECTION_DB: f32 = 30.0;
/// How far a curve may miss a point and still count as reached, in dB.
pub const TOLERANCE_DB: f64 = 0.1;
/// Newton steps at most; a warm start lands in one or two.
const STEPS: usize = 8;
/// The step that measures each section's slope, in dB.
const PROBE_DB: f32 = 0.01;
/// Points from this fraction of the sample rate up are past the filters'
/// reach and take no part: their sections stay at 0 dB.
const REACH: f32 = 0.49;

/// The filter point `point` runs as, at `gain_db`.
pub fn section(point: Band, gain_db: f32) -> Band {
    let freq_hz = match point.kind {
        Kind::LowShelf => point.freq_hz * 2.0,
        Kind::HighShelf => point.freq_hz / 2.0,
        Kind::Off | Kind::Peaking => point.freq_hz,
    };
    Band {
        freq_hz,
        gain_db,
        ..point
    }
}

/// The sections of an equalizer's points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sections<const N: usize> {
    /// Each point's filter, at its solved gain.
    pub bands: [Band; N],
    /// The curve passes within [`TOLERANCE_DB`] of every point in reach.
    pub reached: bool,
}

/// The sections whose summed curve at `sample_rate` passes through each of
/// `points` at its gain, the solve starting from the points' own gains, so
/// the same points always give the same sections. A point off, or past the
/// filters' reach, takes no part and its section stays at 0 dB.
pub fn solve<const N: usize>(sample_rate: f32, points: &[Band; N]) -> Sections<N> {
    let taking = |point: &Band| {
        point.kind != Kind::Off
            && point.freq_hz.is_finite()
            && point.gain_db.is_finite()
            && point.freq_hz > 0.0
            && point.freq_hz < REACH * sample_rate
    };
    let part: [bool; N] = std::array::from_fn(|index| taking(&points[index]));
    let angles: [Angle; N] = std::array::from_fn(|index| {
        let freq = if part[index] {
            points[index].freq_hz
        } else {
            1000.0
        };
        Angle::of(sample_rate, freq)
    });
    let mut gains: [f32; N] = std::array::from_fn(|index| {
        if part[index] {
            points[index].gain_db.clamp(-SECTION_DB, SECTION_DB)
        } else {
            0.0
        }
    });
    // `levels[j][i]`: section j's level in dB at point i.
    let levels = |index: usize, gain: f32| -> [f64; N] {
        let coeffs = section(points[index], gain).coeffs(sample_rate);
        std::array::from_fn(|at| 10.0 * coeffs.power(&angles[at]).log10())
    };
    let misses = |table: &[[f64; N]; N]| -> [f64; N] {
        std::array::from_fn(|at| {
            if !part[at] {
                return 0.0;
            }
            let curve: f64 = (0..N).filter(|&j| part[j]).map(|j| table[j][at]).sum();
            f64::from(points[at].gain_db) - curve
        })
    };
    let worst = |miss: &[f64; N]| miss.iter().fold(0.0, |most: f64, m| most.max(m.abs()));
    let mut table = [[0.0; N]; N];
    for j in (0..N).filter(|&j| part[j]) {
        table[j] = levels(j, gains[j]);
    }
    let mut miss = misses(&table);
    // A step can miss more than the one before it: the best gains found go.
    let mut best = (worst(&miss), gains);
    for _ in 0..STEPS {
        if best.0 <= TOLERANCE_DB / 100.0 {
            break;
        }
        // The slope of each section's level at every point, as a column.
        let mut slope = [[0.0; N]; N];
        for j in (0..N).filter(|&j| part[j]) {
            let probed = levels(j, gains[j] + PROBE_DB);
            for at in (0..N).filter(|&at| part[at]) {
                slope[at][j] = (probed[at] - table[j][at]) / f64::from(PROBE_DB);
            }
        }
        let Some(step) = damped_step(&slope, &miss, &part) else {
            break;
        };
        for j in (0..N).filter(|&j| part[j]) {
            gains[j] = (gains[j] + step[j] as f32).clamp(-SECTION_DB, SECTION_DB);
            table[j] = levels(j, gains[j]);
        }
        miss = misses(&table);
        if worst(&miss) < best.0 {
            best = (worst(&miss), gains);
        }
    }
    let (missed, gains) = best;
    Sections {
        bands: std::array::from_fn(|index| section(points[index], gains[index])),
        reached: missed <= TOLERANCE_DB,
    }
}

/// The Levenberg-Marquardt step `(JᵀJ + λI) x = Jᵀr` over the sections that
/// take part, by Gaussian elimination with partial pivoting; a tiny λ keeps
/// two points at one frequency solvable. `None` when no section takes part.
fn damped_step<const N: usize>(
    slope: &[[f64; N]; N],
    miss: &[f64; N],
    part: &[bool; N],
) -> Option<[f64; N]> {
    let mut normal = [[0.0; N]; N];
    let mut right = [0.0; N];
    for row in 0..N {
        if !part[row] {
            // A section outside the solve stays where it is.
            normal[row][row] = 1.0;
            continue;
        }
        for column in 0..N {
            if part[column] {
                normal[row][column] = (0..N).map(|at| slope[at][row] * slope[at][column]).sum();
            }
        }
        right[row] = (0..N).map(|at| slope[at][row] * miss[at]).sum();
    }
    let largest = (0..N)
        .filter(|&index| part[index])
        .map(|index| normal[index][index])
        .fold(0.0, f64::max);
    if largest == 0.0 {
        return None;
    }
    for index in (0..N).filter(|&index| part[index]) {
        normal[index][index] += 1e-9 * largest;
    }
    for pivot in 0..N {
        let best = (pivot..N)
            .max_by(|&a, &b| normal[a][pivot].abs().total_cmp(&normal[b][pivot].abs()))?;
        normal.swap(pivot, best);
        right.swap(pivot, best);
        let lead = normal[pivot][pivot];
        if lead.abs() < f64::MIN_POSITIVE {
            return None;
        }
        for row in pivot + 1..N {
            let factor = normal[row][pivot] / lead;
            if factor != 0.0 {
                for column in pivot..N {
                    normal[row][column] -= factor * normal[pivot][column];
                }
                right[row] -= factor * right[pivot];
            }
        }
    }
    let mut step = [0.0; N];
    for row in (0..N).rev() {
        let known: f64 = (row + 1..N)
            .map(|column| normal[row][column] * step[column])
            .sum();
        step[row] = (right[row] - known) / normal[row][row];
    }
    Some(step)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parametric::Response;
    use crate::{LISTEN_POINTS, POINTS, VOICE_POINTS};

    const RATE: f32 = 48000.0;

    fn with_gains(layout: [Band; POINTS], gains: [f32; POINTS]) -> [Band; POINTS] {
        let mut points = layout;
        for (point, gain) in points.iter_mut().zip(gains) {
            point.gain_db = gain;
        }
        points
    }

    fn solved(points: &[Band; POINTS]) -> Sections<POINTS> {
        solve(RATE, points)
    }

    /// The largest distance in dB between the solved curve and a point.
    fn largest_miss(points: &[Band; POINTS], sections: &Sections<POINTS>) -> f64 {
        let curve = Response::new(RATE, 0.0, &sections.bands);
        points
            .iter()
            .map(|point| (curve.db_at(point.freq_hz) - f64::from(point.gain_db)).abs())
            .fold(0.0, f64::max)
    }

    /// Guards: regression: a solve whose steps miss more than where they
    /// began keeps the best curve found. Oracle: the points' own gains as
    /// sections miss by `start`, measured by [`Response`] apart from it.
    #[test]
    fn solve_keeps_its_best_curve() {
        let mut points = with_gains(LISTEN_POINTS, [0.0; POINTS]);
        points[7].freq_hz = 1030.0;
        points[6].gain_db = 10.0;
        points[7].gain_db = -10.0;
        let start = Sections {
            bands: points.map(|point| section(point, point.gain_db)),
            reached: false,
        };
        let begun = largest_miss(&points, &start);
        let found = largest_miss(&points, &solved(&points));
        assert!(
            found <= begun + 1e-6,
            "{found} dB after the solve, {begun} dB at its start"
        );
    }

    /// Oracle: the curve is the product of the RBJ sections' magnitudes,
    /// computed apart from the solve by [`Response`]; it must pass within
    /// the tolerance of every point.
    #[test]
    fn curve_passes_through_points() {
        let shapes: [[f32; POINTS]; 6] = [
            [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 20.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            [
                0.0, 0.0, 0.0, 0.0, 0.0, 12.0, 12.0, 12.0, 0.0, 0.0, 0.0, 0.0,
            ],
            [20.0; POINTS],
            [
                14.0, 12.0, 10.0, 4.0, 0.0, -3.0, -4.0, -2.0, 0.0, 4.0, 10.0, 12.0,
            ],
            [
                20.0, 20.0, 20.0, 20.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            ],
            [
                6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0, 6.0, -6.0,
            ],
        ];
        for layout in [LISTEN_POINTS, VOICE_POINTS] {
            for gains in shapes {
                let points = with_gains(layout, gains);
                let sections = solved(&points);
                assert!(sections.reached, "{gains:?}");
                let miss = largest_miss(&points, &sections);
                assert!(miss <= TOLERANCE_DB, "{gains:?}: {miss} dB");
            }
        }
    }

    /// Every point at 0 dB needs no filter at all.
    #[test]
    fn flat_points_flat_sections() {
        let sections = solved(&LISTEN_POINTS);
        assert!(sections.reached);
        assert!(sections.bands.iter().all(|band| band.gain_db == 0.0));
    }

    /// Two points a twenty-fourth of an octave apart cannot be 20 dB apart.
    #[test]
    fn impossible_step_not_reached() {
        let mut points = LISTEN_POINTS;
        points[6].gain_db = 10.0;
        points[7].freq_hz = points[6].freq_hz * 2f32.powf(1.0 / 24.0);
        points[7].gain_db = -10.0;
        assert!(!solved(&points).reached);
    }

    /// At a 16 kHz rate the points from 7.84 kHz up leave the solve; the
    /// others are still reached.
    #[test]
    fn points_past_reach_leave_solve() {
        let mut points = with_gains(LISTEN_POINTS, [3.0; POINTS]);
        points[11].gain_db = 20.0;
        let sections = solve(16000.0, &points);
        assert!(sections.reached);
        assert_eq!(sections.bands[10].gain_db, 0.0);
        assert_eq!(sections.bands[11].gain_db, 0.0);
        let curve = Response::new(16000.0, 0.0, &sections.bands);
        for point in &points[..10] {
            assert!((curve.db_at(point.freq_hz) - 3.0).abs() <= TOLERANCE_DB);
        }
    }

    /// A shelf sits an octave inside its point.
    #[test]
    fn shelves_sit_inside() {
        assert_eq!(section(LISTEN_POINTS[0], 1.0).freq_hz, 64.0);
        assert_eq!(section(LISTEN_POINTS[11], 1.0).freq_hz, 8000.0);
        assert_eq!(section(LISTEN_POINTS[5], 1.0).freq_hz, 600.0);
    }
}
