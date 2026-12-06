//! Merging a bracket into one raw (CFA) image, before demosaicing.
//!
//! Each pixel is a weighted average of `signal / relative_exposure` over the frames. The weight is
//! `relative_exposure²` (inverse read-noise variance: longer exposures are much cleaner), faded to
//! zero as the pixel approaches clipping. The fade is decided per 2x2 Bayer block from its
//! brightest pixel, so all four colors of a block switch frames together and transitions don't
//! produce color fringes. Blocks clipped in every frame take the shortest frame's value.

use crate::frame::{ActiveArea, Frame};
use rayon::prelude::*;

/// Start fading a frame out when a block's brightest pixel passes this fraction of clip...
const FADE_START: f32 = 0.80;
/// ...and ignore the frame entirely from here on.
const FADE_END: f32 = 0.95;

/// Merges frames (sorted darkest first) into a CFA image of the active area.
/// `rel[i]` is frame i's exposure relative to the reference frame; `scale` turns reference-frame
/// raw units into output units. The result is black subtracted but not white balanced.
pub fn merge(frames: &[Frame], rel: &[f32], scale: f32) -> Vec<f32> {
    let area = ActiveArea::of(&frames[0].meta);
    let aw = area.width;
    let mut out = vec![0f32; aw * area.height];

    out.par_chunks_mut(aw * 2).enumerate().for_each(|(block_row, rows)| {
        let y0 = area.top + block_row * 2;
        let bh = rows.len() / aw;
        for bx in (0..aw).step_by(2) {
            let x0 = area.left + bx;
            let bw = (aw - bx).min(2);
            // full-sensor coordinates of the block's pixels, and their index within the block
            let block = || (0..bh).flat_map(move |dy| (0..bw).map(move |dx| (dy * 2 + dx, y0 + dy, x0 + dx)));

            let mut acc = [0f32; 4];
            let mut weight_sum = 0f32;
            for (f, &r) in frames.iter().zip(rel) {
                let mut peak = 0f32;
                let mut vals = [0f32; 4];
                for (k, y, x) in block() {
                    let c = f.color(y, x);
                    peak = peak.max(f.level(y, x, c));
                    vals[k] = f.signal(y, x, c) * scale / r;
                }
                let weight = r * r * (1.0 - smoothstep(FADE_START, FADE_END, peak));
                if weight > 0.0 {
                    for k in 0..4 {
                        acc[k] += weight * vals[k];
                    }
                    weight_sum += weight;
                }
            }

            if weight_sum == 0.0 {
                // clipped in every frame: take the shortest exposure as it is
                let (f, r) = (&frames[0], rel[0]);
                for (k, y, x) in block() {
                    acc[k] = f.signal(y, x, f.color(y, x)) * scale / r;
                }
                weight_sum = 1.0;
            }

            for (k, y, x) in block() {
                rows[(y - y0) * aw + (x - area.left)] = acc[k] / weight_sum;
            }
        }
    });
    out
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
