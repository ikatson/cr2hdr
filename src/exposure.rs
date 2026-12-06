//! Ordering a bracket and finding each frame's exposure relative to the others.
//!
//! Ratios are measured from the images themselves: the median of per-pixel ratios. EXIF is the
//! starting guess and a sanity check: cameras round shutter speeds (Canon's "1/125" is really
//! 1/128), and the light may change during a bracket.
//!
//! Pixels are selected by the brighter frame's value only. The brighter frame has little relative
//! noise, so the selection is independent of the darker frame's noise, and since the median commutes
//! with 1/x, the median ratio stays unbiased. Selecting on both frames ("above the noise in the dark
//! one, below clip in the bright one") is biased: once the frames are ~5 stops apart, the only
//! pixels passing both tests are the ones where noise happened to push the ratio down.

use crate::frame::{ActiveArea, Frame};
use anyhow::{bail, Result};
use rayon::prelude::*;

/// Use pixels below this fraction of clip in the brighter frame...
const MEASURE_MAX_LEVEL: f32 = 0.80;
/// ...whose expected signal in the darker frame is at least this many times its read noise.
const MEASURE_MIN_SNR: f32 = 10.0;
/// Fewer usable pixels than this and the measurement is not trusted.
const MEASURE_MIN_PIXELS: usize = 2000;
/// Each pass re-selects pixels using the previous pass's ratio.
const MEASURE_PASSES: usize = 3;
/// Warn when measurement and EXIF disagree by more than this many stops.
const WARN_EV: f64 = 0.5;

fn all_have_exif(frames: &[Frame]) -> bool {
    frames.iter().all(|f| f.exif.is_some())
}

/// Sorts frames darkest first: by EXIF exposure, or by mean raw level without EXIF.
pub fn sort_darkest_first(frames: &mut [Frame], exif_only: bool) -> Result<()> {
    if all_have_exif(frames) {
        frames.sort_by(|a, b| a.exif.unwrap().index().total_cmp(&b.exif.unwrap().index()));
    } else if frames.len() > 1 {
        if exif_only {
            bail!("--exif-ratios given but some files have no exposure EXIF");
        }
        frames.sort_by_cached_key(|f| f.data.iter().step_by(97).map(|&v| v as u64).sum::<u64>());
    }
    Ok(())
}

/// Exposure of each frame (sorted darkest first) relative to the first one.
pub fn relative_exposures(frames: &[Frame], exif_only: bool) -> Result<Vec<f64>> {
    let have_exif = all_have_exif(frames);
    let mut k = vec![1f64; frames.len()];
    for i in 1..frames.len() {
        let (a, b) = (&frames[i - 1], &frames[i]);
        let exif = have_exif.then(|| b.exif.unwrap().index() / a.exif.unwrap().index());
        let measured = if exif_only { None } else { measure_ratio(a, b, exif) };
        let ratio = match (measured, exif) {
            (Some((r, pixels)), exif) => {
                let r = r as f64;
                let note = exif
                    .map(|e| format!("EXIF {:+.3} EV, diff {:+.3} EV", e.log2(), (r / e).log2()))
                    .unwrap_or_default();
                println!("  ratio {} -> {}: measured {:+.3} EV from {} px  {}", a.name, b.name, r.log2(), pixels, note);
                if exif.is_some_and(|e| (r / e).log2().abs() > WARN_EV) {
                    println!("    warning: measured ratio is far from EXIF - moving scene, flash, or wrong order?");
                }
                r
            }
            (None, Some(e)) => {
                let why = if exif_only { "" } else { " (not enough overlap to measure)" };
                println!("  ratio {} -> {}: EXIF {:+.3} EV{}", a.name, b.name, e.log2(), why);
                e
            }
            (None, None) => bail!(
                "cannot determine exposure ratio between {} and {} (no EXIF, no usable overlap)",
                a.name, b.name
            ),
        };
        k[i] = k[i - 1] * ratio;
    }
    Ok(k)
}

/// Brightness ratio b / a (b the brighter frame) and the number of pixels it was measured on.
/// `guess` (from EXIF) decides which pixels have enough signal in `a`; without one, a rough
/// ratio of sums is used to start.
fn measure_ratio(a: &Frame, b: &Frame, guess: Option<f64>) -> Option<(f32, usize)> {
    let mut guess = match guess {
        Some(g) => g as f32,
        None => rough_ratio(a, b)?,
    };
    let mut result = None;
    for _ in 0..MEASURE_PASSES {
        let min_b_signal = guess * MEASURE_MIN_SNR * a.read_noise.max(1.0);
        let mut ratios: Vec<f32> = sample(a)
            .filter_map(|(y, x, c)| {
                let usable = b.level(y, x, c) < MEASURE_MAX_LEVEL && b.signal(y, x, c) >= min_b_signal;
                usable.then(|| b.signal(y, x, c) / a.signal(y, x, c))
            })
            .collect();
        if ratios.len() < MEASURE_MIN_PIXELS {
            break;
        }
        guess = median(&mut ratios);
        result = Some((guess, ratios.len()));
    }
    result
}

/// Starting guess without EXIF: sum of b / sum of a over pixels unclipped in b. Linear sums are
/// not thrown off by a's noise, but moving objects can skew them; the passes above fix that.
fn rough_ratio(a: &Frame, b: &Frame) -> Option<f32> {
    let (sa, sb) = sample(a)
        .filter(|&(y, x, c)| b.level(y, x, c) < MEASURE_MAX_LEVEL)
        .map(|(y, x, c)| (a.signal(y, x, c) as f64, b.signal(y, x, c) as f64))
        .reduce(|| (0.0, 0.0), |p, q| (p.0 + q.0, p.1 + q.1));
    (sa > 0.0).then(|| (sb / sa) as f32)
}

/// Every 3rd pixel of every 3rd row of the active area, as (y, x, color).
fn sample(a: &Frame) -> impl ParallelIterator<Item = (usize, usize, usize)> + '_ {
    let area = ActiveArea::of(&a.meta);
    (area.top..area.top + area.height).into_par_iter().step_by(3).flat_map_iter(move |y| {
        (area.left..area.left + area.width).step_by(3).map(move |x| (y, x, a.color(y, x)))
    })
}

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1
}
