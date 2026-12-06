//! Writing the EXR, and a short report on what is in it.

use anyhow::{Context, Result};
use exr::meta::attribute::Chromaticities;
use exr::prelude::{f16, Encoding, Image, Layer, LayerAttributes, SpecificChannels, Vec2, WritableImage};
use std::path::Path;

const HALF_MAX: f32 = 65000.0;

/// Prints the luminance distribution (and warns if half floats can't hold the values).
pub fn print_stats(img: &[[f32; 3]], float32: bool) {
    let mut lum: Vec<f32> = img
        .iter()
        .step_by(7)
        .map(|p| 0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2])
        .filter(|v| *v > 0.0)
        .collect();
    if lum.len() > 100 {
        lum.sort_unstable_by(|a, b| a.total_cmp(b));
        let q = |p: f64| lum[((lum.len() - 1) as f64 * p) as usize];
        println!(
            "  luminance p0.1={:.4e} median={:.4} p99={:.4} max={:.4} (~{:.1} stops p0.1..max)",
            q(0.001), q(0.5), q(0.99), q(1.0), (q(1.0) / q(0.001)).log2()
        );
    }
    if !float32 && img.iter().flatten().any(|v| v.abs() > HALF_MAX) {
        println!("  warning: values exceed half-float range, use --float32 or a lower --ev");
    }
}

/// Writes a linear Rec.709 RGB image (ZIP compressed, with Rec.709 chromaticities).
pub fn write_exr(path: &Path, img: &[[f32; 3]], w: usize, h: usize, float32: bool) -> Result<()> {
    let size = Vec2(w, h);
    let rec709 = Chromaticities {
        red: Vec2(0.64, 0.33),
        green: Vec2(0.30, 0.60),
        blue: Vec2(0.15, 0.06),
        white: Vec2(0.3127, 0.3290),
    };
    let result = if float32 {
        let channels = SpecificChannels::rgb(|p: Vec2<usize>| {
            let v = img[p.y() * w + p.x()];
            (v[0], v[1], v[2])
        });
        let mut image = Image::from_layer(Layer::new(size, LayerAttributes::default(), Encoding::SMALL_LOSSLESS, channels));
        image.attributes.chromaticities = Some(rec709);
        image.write().to_file(path)
    } else {
        let channels = SpecificChannels::rgb(|p: Vec2<usize>| {
            let v = img[p.y() * w + p.x()];
            (f16::from_f32(v[0]), f16::from_f32(v[1]), f16::from_f32(v[2]))
        });
        let mut image = Image::from_layer(Layer::new(size, LayerAttributes::default(), Encoding::SMALL_LOSSLESS, channels));
        image.attributes.chromaticities = Some(rec709);
        image.write().to_file(path)
    };
    result.with_context(|| format!("writing {}", path.display()))
}
