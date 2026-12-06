//! CFA (Bayer) image -> RGB image.

use crate::frame::Bayer;
use rayon::prelude::*;

/// Malvar-He-Cutler (2004) linear demosaic: bilinear interpolation corrected by the
/// gradient of the channel that was actually sampled at the pixel. Full resolution.
pub fn malvar_he_cutler(cfa: &[f32], w: usize, h: usize, bayer: &Bayer) -> Vec<[f32; 3]> {
    // mirror at the borders, keeping the CFA phase (-1 -> 1, n -> n - 2)
    let mirror = |i: isize, n: usize| -> usize {
        let n = n as isize;
        (if i < 0 { -i } else if i >= n { 2 * (n - 1) - i } else { i }) as usize
    };

    let mut out = vec![[0f32; 3]; w * h];
    out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for x in 0..w {
            let p = |dy: isize, dx: isize| cfa[mirror(y as isize + dy, h) * w + mirror(x as isize + dx, w)];
            let c = bayer.color(y, x);
            let center = p(0, 0);
            let cross1 = p(-1, 0) + p(1, 0) + p(0, -1) + p(0, 1);
            let cross2 = p(-2, 0) + p(2, 0) + p(0, -2) + p(0, 2);
            let diag1 = p(-1, -1) + p(-1, 1) + p(1, -1) + p(1, 1);

            let mut px = [0f32; 3];
            px[c] = center;
            if c == 1 {
                // green site: one of R/B sits left/right of it (row kernel), the other above/below (column kernel)
                let horiz = (p(0, -1) + p(0, 1)) * 4.0 - (p(0, -2) + p(0, 2)) + (p(-2, 0) + p(2, 0)) * 0.5;
                let vert = (p(-1, 0) + p(1, 0)) * 4.0 - (p(-2, 0) + p(2, 0)) + (p(0, -2) + p(0, 2)) * 0.5;
                let row_color = bayer.color(y, mirror(x as isize + 1, w));
                let col_color = 2 - row_color; // the other one of R (0) and B (2)
                px[row_color] = (5.0 * center - diag1 + horiz) / 8.0;
                px[col_color] = (5.0 * center - diag1 + vert) / 8.0;
            } else {
                // red or blue site: green from the cross, the opposite color from the diagonals
                px[1] = (4.0 * center + 2.0 * cross1 - cross2) / 8.0;
                px[2 - c] = (6.0 * center + 2.0 * diag1 - 1.5 * cross2) / 8.0;
            }
            row[x] = px;
        }
    });
    out
}

/// Half-resolution "demosaic": each 2x2 Bayer block becomes one pixel (greens averaged).
/// No interpolation, so no demosaicing artifacts. Returns the image and its size.
pub fn bin_2x2(cfa: &[f32], w: usize, h: usize, bayer: &Bayer) -> (Vec<[f32; 3]>, usize, usize) {
    let (ow, oh) = (w / 2, h / 2);
    let mut out = vec![[0f32; 3]; ow * oh];
    out.par_chunks_mut(ow).enumerate().for_each(|(oy, row)| {
        for (ox, out_px) in row.iter_mut().enumerate() {
            let mut px = [0f32; 3];
            for dy in 0..2 {
                for dx in 0..2 {
                    let (y, x) = (oy * 2 + dy, ox * 2 + dx);
                    px[bayer.color(y, x)] += cfa[y * w + x];
                }
            }
            px[1] *= 0.5;
            *out_px = px;
        }
    });
    (out, ow, oh)
}
