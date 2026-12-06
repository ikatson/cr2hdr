//! Rotating / flipping the final image according to the camera's orientation tag.

use rawloader::Orientation;
use rayon::prelude::*;

/// Returns the image as it should be displayed, with its new size.
pub fn apply(img: Vec<[f32; 3]>, w: usize, h: usize, o: Orientation) -> (Vec<[f32; 3]>, usize, usize) {
    if matches!(o, Orientation::Normal | Orientation::Unknown) {
        return (img, w, h);
    }
    let swaps_axes = matches!(o, Orientation::Rotate90 | Orientation::Rotate270 | Orientation::Transpose | Orientation::Transverse);
    let (nw, nh) = if swaps_axes { (h, w) } else { (w, h) };

    // where each output pixel (x, y) comes from in the input
    let source = |x: usize, y: usize| -> (usize, usize) {
        match o {
            Orientation::HorizontalFlip => (w - 1 - x, y),
            Orientation::Rotate180 => (w - 1 - x, h - 1 - y),
            Orientation::VerticalFlip => (x, h - 1 - y),
            Orientation::Transpose => (y, x),
            Orientation::Rotate90 => (y, h - 1 - x),
            Orientation::Transverse => (w - 1 - y, h - 1 - x),
            Orientation::Rotate270 => (w - 1 - y, x),
            _ => (x, y),
        }
    };

    let mut out = vec![[0f32; 3]; nw * nh];
    out.par_chunks_mut(nw).enumerate().for_each(|(y, row)| {
        for (x, px) in row.iter_mut().enumerate() {
            let (sx, sy) = source(x, y);
            *px = img[sy * w + sx];
        }
    });
    (out, nw, nh)
}
