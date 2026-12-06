//! One raw file: its pixels, plus what is measured from them (black level, clip point)
//! and the exposure settings from EXIF.

use anyhow::{anyhow, bail, Result};
use rawloader::{RawImage, RawImageData, CFA};
use rayon::prelude::*;
use std::path::{Path, PathBuf};

/// Exposure settings from EXIF.
#[derive(Clone, Copy)]
pub struct Exposure {
    pub time: f64,
    pub f_number: f64,
    pub iso: f64,
}

impl Exposure {
    /// Proportional to the light recorded per pixel: t · ISO / N².
    pub fn index(&self) -> f64 {
        self.time * self.iso / (self.f_number * self.f_number)
    }
}

/// The light-receiving part of the sensor, in full-sensor pixel coordinates.
#[derive(Clone, Copy)]
pub struct ActiveArea {
    pub top: usize,
    pub left: usize,
    pub width: usize,
    pub height: usize,
}

impl ActiveArea {
    pub fn of(raw: &RawImage) -> Self {
        let [top, right, bottom, left] = raw.crops;
        Self { top, left, width: raw.width - left - right, height: raw.height - top - bottom }
    }
}

/// Bayer color lookup in active-area coordinates: 0 = R, 1 = G, 2 = B.
pub struct Bayer {
    cfa: CFA,
    top: usize,
    left: usize,
}

impl Bayer {
    pub fn of(raw: &RawImage) -> Self {
        let area = ActiveArea::of(raw);
        Self { cfa: raw.cfa.clone(), top: area.top, left: area.left }
    }

    #[inline]
    pub fn color(&self, y: usize, x: usize) -> usize {
        self.cfa.color_at(y + self.top, x + self.left).min(2)
    }
}

pub struct Frame {
    pub name: String,
    /// Decoder metadata. Its pixel buffer has been moved out into `data`.
    pub meta: RawImage,
    /// Raw sensor values of the whole sensor (masked borders included), row-major.
    pub data: Vec<u16>,
    /// Black level per CFA color (R, G, B, E), measured from the masked border.
    pub black: [f32; 4],
    /// Read noise in raw units: standard deviation of the masked border.
    pub read_noise: f32,
    /// Raw value at which each CFA color clips.
    pub sat: [f32; 4],
    /// Whether `sat` was seen in this frame's data, rather than taken from the decoder.
    pub sat_found: [bool; 4],
    pub exif: Option<Exposure>,
}

impl Frame {
    pub fn load(path: &Path) -> Result<Frame> {
        let mut raw = rawloader::decode_file(path).map_err(|e| anyhow!("{}: cannot decode: {:?}", path.display(), e))?;
        if raw.cpp != 1 {
            bail!("{}: not a Bayer CFA raw (cpp = {})", path.display(), raw.cpp);
        }
        let data = match std::mem::replace(&mut raw.data, RawImageData::Integer(Vec::new())) {
            RawImageData::Integer(d) => d,
            RawImageData::Float(_) => bail!("{}: float raw data is not supported", path.display()),
        };
        let (black, read_noise) = measure_black(&raw, &data);
        let (sat, sat_found) = detect_clip(&raw, &data, &black);
        let name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Frame { name, exif: read_exif(path), meta: raw, data, black, read_noise, sat, sat_found })
    }

    /// CFA color (0 = R, 1 = G, 2 = B, 3 = E) of a full-sensor pixel.
    #[inline]
    pub fn color(&self, y: usize, x: usize) -> usize {
        self.meta.cfa.color_at(y, x)
    }

    /// Black-subtracted raw value of a full-sensor pixel of color `c`.
    #[inline]
    pub fn signal(&self, y: usize, x: usize, c: usize) -> f32 {
        self.data[y * self.meta.width + x] as f32 - self.black[c]
    }

    /// Signal as a fraction of its color's clip range: 0 = black, 1 = clipped.
    #[inline]
    pub fn level(&self, y: usize, x: usize, c: usize) -> f32 {
        self.signal(y, x, c) / (self.sat[c] - self.black[c])
    }
}

/// Loads all files in parallel, checks they come from the same camera, and fills in
/// clip points for frames where nothing clipped.
pub fn load_all(paths: &[PathBuf]) -> Result<Vec<Frame>> {
    let mut frames: Vec<Frame> = paths.par_iter().map(|p| Frame::load(p)).collect::<Result<_>>()?;
    let first = &frames[0];
    for f in &frames[1..] {
        if (f.meta.width, f.meta.height, &f.meta.clean_model) != (first.meta.width, first.meta.height, &first.meta.clean_model) {
            bail!("{} and {} are from different cameras or sizes", first.name, f.name);
        }
    }
    share_clip_levels(&mut frames);
    Ok(frames)
}

/// Frames with nothing clipped never show their clip point. They come from the same camera,
/// so they borrow the lowest clip level seen in the frames that do clip, which is more
/// reliable than the decoder's nominal white level.
fn share_clip_levels(frames: &mut [Frame]) {
    for c in 0..4 {
        let seen = frames.iter().filter(|f| f.sat_found[c]).map(|f| f.sat[c]).fold(f32::MAX, f32::min);
        if seen < f32::MAX {
            for f in frames.iter_mut().filter(|f| !f.sat_found[c]) {
                f.sat[c] = seen;
            }
        }
    }
}

/// Black level per CFA color and read noise, from the sensor's masked (optically black) areas.
/// Falls back to the decoder's black levels if there are no masked areas.
fn measure_black(raw: &RawImage, data: &[u16]) -> ([f32; 4], f32) {
    let (w, h) = (raw.width, raw.height);
    let mut samples: [Vec<u16>; 4] = Default::default();
    for &(top, right, bottom, left) in &raw.blackareas {
        // stay 2 pixels away from the edges of the masked area
        let (t, l) = (top as usize + 2, left as usize + 2);
        let (b, r) = ((bottom as usize).min(h).saturating_sub(2), (right as usize).min(w).saturating_sub(2));
        for y in t..b {
            for x in l..r {
                samples[raw.cfa.color_at(y, x)].push(data[y * w + x]);
            }
        }
    }
    let mut black = raw.blacklevels.map(|b| b as f32);
    let mut read_noise = 0.0;
    for c in 0..4 {
        if samples[c].len() > 1000 {
            let (mean, sd) = robust_mean_std(&samples[c]);
            black[c] = mean;
            read_noise = f32::max(read_noise, sd);
        }
    }
    (black, read_noise)
}

/// Clip point per CFA color. A clipped sensor piles many pixels up at its maximum value: if
/// there is such a pile, it is the clip point. Otherwise the decoder's white level is used.
fn detect_clip(raw: &RawImage, data: &[u16], black: &[f32; 4]) -> ([f32; 4], [bool; 4]) {
    let w = raw.width;
    let area = ActiveArea::of(raw);
    let pixels = || {
        (area.top..area.top + area.height)
            .flat_map(move |y| (area.left..area.left + area.width).map(move |x| (raw.cfa.color_at(y, x), data[y * w + x])))
    };

    let mut maxv = [0u16; 4];
    let mut counts = [0usize; 4];
    for (c, v) in pixels() {
        maxv[c] = maxv[c].max(v);
        counts[c] += 1;
    }

    let mut sat = raw.whitelevels.map(|v| v as f32);
    let mut found = [false; 4];
    for c in 0..4 {
        if counts[c] == 0 {
            continue;
        }
        let range = sat[c] - black[c];
        let near_max = (maxv[c] as f32 - 0.002 * range).max(0.0) as u16;
        let pile = pixels().filter(|&(pc, v)| pc == c && v >= near_max).count();
        let bright_enough = maxv[c] as f32 > black[c] + 0.5 * range;
        if bright_enough && pile >= 50.max(counts[c] / 100_000) {
            sat[c] = maxv[c] as f32;
            found[c] = true;
        }
    }
    (sat, found)
}

/// Mean and standard deviation, ignoring values more than 4 sigma out (hot pixels).
fn robust_mean_std(v: &[u16]) -> (f32, f32) {
    let stats = |it: &mut dyn Iterator<Item = f64>| {
        let (mut n, mut s, mut s2) = (0f64, 0f64, 0f64);
        for x in it {
            n += 1.0;
            s += x;
            s2 += x * x;
        }
        let m = s / n.max(1.0);
        (m, (s2 / n.max(1.0) - m * m).max(0.0).sqrt())
    };
    let (m, sd) = stats(&mut v.iter().map(|&x| x as f64));
    let lim = 4.0 * sd.max(0.5);
    let (m2, sd2) = stats(&mut v.iter().map(|&x| x as f64).filter(|x| (x - m).abs() <= lim));
    (m2 as f32, sd2 as f32)
}

fn read_exif(path: &Path) -> Option<Exposure> {
    let file = std::fs::File::open(path).ok()?;
    let ex = exif::Reader::new().read_from_container(&mut std::io::BufReader::new(file)).ok()?;
    let rational = |tag| match &ex.get_field(tag, exif::In::PRIMARY)?.value {
        exif::Value::Rational(v) => v.first().map(|r| r.to_f64()),
        _ => None,
    };
    let iso = ex.get_field(exif::Tag::PhotographicSensitivity, exif::In::PRIMARY)?.value.get_uint(0)? as f64;
    Some(Exposure { time: rational(exif::Tag::ExposureTime)?, f_number: rational(exif::Tag::FNumber)?, iso })
}
