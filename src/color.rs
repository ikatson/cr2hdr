//! White balance and camera RGB -> linear Rec.709.

use crate::frame::{Bayer, Frame};
use anyhow::{bail, Result};
use rawloader::RawImage;
use rayon::prelude::*;

pub type Matrix3 = [[f32; 3]; 3];

const SRGB_TO_XYZ: Matrix3 = [
    [0.4124564, 0.3575761, 0.1804375],
    [0.2126729, 0.7151522, 0.0721750],
    [0.0193339, 0.119192, 0.9503041],
];

/// White balance multipliers (R, G, B), normalized to G = 1: the user's, or the camera's as-shot ones.
pub fn white_balance(meta: &RawImage, user: Option<&[f32]>) -> [f32; 3] {
    let mut wb = match user {
        Some(v) => [v[0], v[1], v[2]],
        None => [meta.wb_coeffs[0], meta.wb_coeffs[1], meta.wb_coeffs[2]],
    };
    if !wb.iter().all(|v| v.is_finite() && *v > 0.0) {
        println!("  warning: no usable white balance in file, using 1/1/1");
        wb = [1.0; 3];
    }
    let g = wb[1];
    wb.map(|v| v / g)
}

/// Output level at which white-balanced data is clipped. The shortest frame clips each color at
/// `sat - black`; after white balance, anything at or above the lowest of those levels is clipped
/// data whose real color is unknown. Clamping all channels there keeps blown highlights neutral.
pub fn neutral_clip_level(shortest: &Frame, scale: f32, rel_exposure: f32, wb: [f32; 3]) -> f32 {
    (0..3)
        .map(|c| (shortest.sat[c] - shortest.black[c]) * scale / rel_exposure * wb[c])
        .fold(f32::MAX, f32::min)
}

/// Applies white balance to a CFA image (in place) and clamps it at `clip`.
pub fn apply_white_balance(cfa: &mut [f32], width: usize, bayer: &Bayer, wb: [f32; 3], clip: f32) {
    cfa.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
        for (x, v) in row.iter_mut().enumerate() {
            *v = (*v * wb[bayer.color(y, x)]).min(clip);
        }
    });
}

/// Matrix from white-balanced camera RGB to linear Rec.709, the way dcraw builds it: from the
/// camera's XYZ -> camera matrix, with rows normalized so that camera white maps to RGB white.
pub fn camera_to_rec709(meta: &RawImage) -> Result<Matrix3> {
    let xyz_to_cam: Matrix3 = [meta.xyz_to_cam[0], meta.xyz_to_cam[1], meta.xyz_to_cam[2]];
    if xyz_to_cam.iter().flatten().all(|v| *v == 0.0) {
        bail!("no color matrix for {} {} in rawloader's camera database", meta.clean_make, meta.clean_model);
    }
    let mut cam_from_rgb = mul(&xyz_to_cam, &SRGB_TO_XYZ);
    for row in cam_from_rgb.iter_mut() {
        let sum: f32 = row.iter().sum();
        row.iter_mut().for_each(|v| *v /= sum);
    }
    Ok(invert(&cam_from_rgb))
}

/// Multiplies every pixel by `m` (in place).
pub fn transform(img: &mut [[f32; 3]], m: &Matrix3) {
    img.par_iter_mut().for_each(|p| {
        let c = *p;
        *p = [0, 1, 2].map(|i| m[i][0] * c[0] + m[i][1] * c[1] + m[i][2] * c[2]);
    });
}

pub fn scaled(m: &Matrix3, s: f32) -> Matrix3 {
    m.map(|row| row.map(|v| v * s))
}

fn mul(a: &Matrix3, b: &Matrix3) -> Matrix3 {
    let mut r = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                r[i][j] += a[i][k] * b[k][j];
            }
        }
    }
    r
}

fn invert(m: &Matrix3) -> Matrix3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        [(e * i - f * h) / det, (c * h - b * i) / det, (b * f - c * e) / det],
        [(f * g - d * i) / det, (a * i - c * g) / det, (c * d - a * f) / det],
        [(d * h - e * g) / det, (b * g - a * h) / det, (a * e - b * d) / det],
    ]
}
