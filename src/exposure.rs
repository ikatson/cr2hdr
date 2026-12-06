//! Ordering a bracket and finding each frame's exposure relative to the others.
//!
//! Ratios are measured from the images themselves (median of per-pixel ratios over pixels that are
//! well exposed in both frames). EXIF is used for ordering and as a sanity check: cameras round
//! shutter speeds (Canon's "1/125" is really 1/128), and the light may change during a bracket.

use crate::frame::{ActiveArea, Frame};
use anyhow::{bail, Result};
use rayon::prelude::*;

/// A pixel is used for measuring when it is above this fraction of clip in the darker frame...
const MEASURE_MIN_LEVEL: f32 = 0.02;
/// ...and below this fraction of clip in both frames.
const MEASURE_MAX_LEVEL: f32 = 0.85;
/// Fewer usable pixels than this and the measurement is not trusted.
const MEASURE_MIN_PIXELS: usize = 2000;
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
        let measured = if exif_only { None } else { measure_ratio(a, b) };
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

/// Brightness ratio b / a and the number of pixels it was measured on, sampling every 3rd pixel.
fn measure_ratio(a: &Frame, b: &Frame) -> Option<(f32, usize)> {
    let area = ActiveArea::of(&a.meta);
    let rows: Vec<usize> = (area.top..area.top + area.height).step_by(3).collect();
    let mut ratios: Vec<f32> = rows
        .par_iter()
        .flat_map_iter(|&y| {
            (area.left..area.left + area.width).step_by(3).filter_map(move |x| {
                let c = a.color(y, x);
                let usable = a.level(y, x, c) > MEASURE_MIN_LEVEL
                    && a.level(y, x, c) < MEASURE_MAX_LEVEL
                    && b.level(y, x, c) < MEASURE_MAX_LEVEL;
                usable.then(|| b.signal(y, x, c) / a.signal(y, x, c))
            })
        })
        .collect();
    if ratios.len() < MEASURE_MIN_PIXELS {
        return None;
    }
    let n = ratios.len();
    Some((median(&mut ratios), n))
}

fn median(v: &mut [f32]) -> f32 {
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, |a, b| a.total_cmp(b)).1
}
