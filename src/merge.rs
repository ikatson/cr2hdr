//! Merging a bracket into one raw (CFA) image, before demosaicing.
//!
//! Each pixel is a weighted average of `signal / relative_exposure` over the frames. The weight is
//! `relative_exposure²` (inverse read-noise variance: longer exposures are much cleaner), faded to
//! zero as the pixel approaches clipping. The fade is decided per 2x2 Bayer block from its
//! brightest pixel, so all four colors of a block switch frames together and transitions don't
//! produce color fringes. Blocks clipped in every frame take the shortest frame's value.
//!
//! Ghosts: a clipped pixel is still information, the true brightness is at least the clip level.
//! When the merged estimate is well below the clip level of a frame the pixel is clipped in, the
//! frames disagree (something moved, or flare / blooming around a bright edge). Left alone, such a
//! block gets the short frame's value, which is mostly noise once amplified. Instead the whole
//! block takes the view of the shortest frame that clipped there: its clipped pixels at its
//! neutral (white-balanced) clip level, so they come out white rather than tinted, and its
//! unclipped pixels as they are. Blocks where the frames agree are not touched.

use crate::color::neutral_clip_level;
use crate::frame::{ActiveArea, Frame};
use rayon::prelude::*;

/// Start fading a frame out when a block's brightest pixel passes this fraction of clip...
const FADE_START: f32 = 0.80;
/// ...and ignore the frame entirely from here on. Pixels this bright count as clipped.
const FADE_END: f32 = 0.95;
/// A clipped pixel whose merged value is below this fraction of the clip level marks a ghost.
const GHOST_THRESHOLD: f32 = 0.75;

/// The view of a frame that was excluded from a block for clipping.
struct ClippedView {
    neutral: f32,
    vals: [f32; 4],
    clipped: [bool; 4],
}

/// Merges frames (sorted darkest first) into a white-balanced CFA image of the active area.
/// `rel[i]` is frame i's exposure relative to the reference frame; `scale` turns reference-frame
/// raw units into output units; `wb` are the white balance multipliers.
pub fn merge(frames: &[Frame], rel: &[f32], scale: f32, wb: [f32; 3]) -> Vec<f32> {
    let area = ActiveArea::of(&frames[0].meta);
    let aw = area.width;
    let neutral: Vec<f32> = frames.iter().zip(rel).map(|(f, &r)| neutral_clip_level(f, scale, r, wb)).collect();
    let mut out = vec![0f32; aw * area.height];

    out.par_chunks_mut(aw * 2).enumerate().for_each(|(block_row, rows)| {
        let y0 = area.top + block_row * 2;
        let bh = rows.len() / aw;
        for bx in (0..aw).step_by(2) {
            let x0 = area.left + bx;
            let bw = (aw - bx).min(2);
            // full-sensor coordinates of the block's pixels, and their index within the block
            let block = || (0..bh).flat_map(move |dy| (0..bw).map(move |dx| (dy * 2 + dx, y0 + dy, x0 + dx)));
            // white-balanced value of a pixel of frame f, in output units
            let value = |f: &Frame, r: f32, y: usize, x: usize| {
                let c = f.color(y, x);
                f.signal(y, x, c) * scale / r * wb[c.min(2)]
            };

            let mut acc = [0f32; 4];
            let mut weight_sum = 0f32;
            // the shortest frame excluded for clipping: highest neutral level, the strongest bound
            let mut clipped_view: Option<ClippedView> = None;
            for (i, (f, &r)) in frames.iter().zip(rel).enumerate() {
                let mut peak = 0f32;
                let mut vals = [0f32; 4];
                let mut clipped = [false; 4];
                for (k, y, x) in block() {
                    let level = f.level(y, x, f.color(y, x));
                    peak = peak.max(level);
                    vals[k] = value(f, r, y, x);
                    clipped[k] = level >= FADE_END;
                }
                let weight = r * r * (1.0 - smoothstep(FADE_START, FADE_END, peak));
                if weight > 0.0 {
                    for k in 0..4 {
                        acc[k] += weight * vals[k];
                    }
                    weight_sum += weight;
                } else if clipped_view.is_none() {
                    clipped_view = Some(ClippedView { neutral: neutral[i], vals, clipped });
                }
            }

            if weight_sum == 0.0 {
                // clipped in every frame: take the shortest exposure as it is
                for (k, y, x) in block() {
                    acc[k] = value(&frames[0], rel[0], y, x);
                }
                weight_sum = 1.0;
            }

            let mut merged = acc.map(|a| a / weight_sum);
            if let Some(v) = clipped_view {
                let ghost = (0..4).any(|k| v.clipped[k] && merged[k] < GHOST_THRESHOLD * v.neutral);
                if ghost {
                    merged = std::array::from_fn(|k| if v.clipped[k] { v.neutral } else { v.vals[k] });
                }
            }
            for (k, y, x) in block() {
                rows[(y - y0) * aw + (x - area.left)] = merged[k];
            }
        }
    });
    out
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
