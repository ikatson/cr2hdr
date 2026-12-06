//! cr2hdr: camera raw file(s) -> linear OpenEXR (Rec.709 primaries).
//!
//! One input is simply converted. Several inputs (an exposure bracket shot on a tripod) are
//! merged in the raw domain, before demosaicing:
//!
//! 1. [`frame`]: decode each file, measure its black level and clip point
//! 2. [`exposure`]: sort the frames and measure their exposure ratios
//! 3. [`merge`]: noise-weighted average of the unclipped frames, per 2x2 Bayer block
//! 4. [`color`]: white balance, neutral highlight clip
//! 5. [`demosaic`]: Bayer -> RGB
//! 6. [`color`]: camera RGB -> linear Rec.709, [`orient`]: rotate, [`output`]: write the EXR
//!
//! Output scale: 1.0 = clip level of the middle exposure (of the file itself for a single input).

mod cli;
mod color;
mod demosaic;
mod exposure;
mod frame;
mod merge;
mod orient;
mod output;

use anyhow::Result;
use frame::{ActiveArea, Bayer, Frame};

fn main() -> Result<()> {
    let args = cli::Args::parse_expanded()?;
    let started = std::time::Instant::now();

    let mut frames = frame::load_all(&args.inputs)?;
    exposure::sort_darkest_first(&mut frames, args.exif_ratios)?;
    print_frames(&frames);

    // Exposures relative to the reference (middle) frame, whose clip level becomes 1.0.
    let k = exposure::relative_exposures(&frames, args.exif_ratios)?;
    let n = frames.len();
    let reference = &frames[n / 2];
    let rel: Vec<f32> = k.iter().map(|&v| (v / k[n / 2]) as f32).collect();
    let scale = 1.0 / (reference.sat.iter().take(3).cloned().fold(f32::MAX, f32::min) - reference.black[1]);
    if n > 1 {
        println!("  reference (1.0 = its clip level): {}, total span {:.1} EV", reference.name, (k[n - 1] / k[0]).log2());
    }

    let mut cfa = merge::merge(&frames, &rel, scale);
    let area = ActiveArea::of(&frames[0].meta);
    let bayer = Bayer::of(&frames[0].meta);

    let wb = color::white_balance(&reference.meta, args.wb.as_deref());
    let clip = color::neutral_clip_level(&frames[0], scale, rel[0], wb);
    color::apply_white_balance(&mut cfa, area.width, &bayer, wb, clip);

    let (mut img, w, h) = if args.half {
        demosaic::bin_2x2(&cfa, area.width, area.height, &bayer)
    } else {
        (demosaic::malvar_he_cutler(&cfa, area.width, area.height, &bayer), area.width, area.height)
    };
    drop(cfa);

    let to_rec709 = color::scaled(&color::camera_to_rec709(&reference.meta)?, 2f32.powf(args.ev));
    color::transform(&mut img, &to_rec709);
    let (img, w, h) = orient::apply(img, w, h, reference.meta.orientation);

    output::print_stats(&img, args.float32);
    let out = args.output_path();
    output::write_exr(&out, &img, w, h, args.float32)?;
    println!(
        "wrote {} ({}x{}, {}, linear Rec.709) in {:.1}s",
        out.display(), w, h, if args.float32 { "float32" } else { "half" }, started.elapsed().as_secs_f32()
    );
    Ok(())
}

fn print_frames(frames: &[Frame]) {
    let m = &frames[0].meta;
    let area = ActiveArea::of(m);
    println!(
        "{} {} {}x{}, active area {}x{}, CFA {}",
        m.clean_make, m.clean_model, m.width, m.height, area.width, area.height, m.cfa.to_string()
    );
    for f in frames {
        let exif = f
            .exif
            .map(|e| format!("1/{:<6.4} f/{:<4.3} ISO {:<5}", 1.0 / e.time, e.f_number, e.iso))
            .unwrap_or("no EXIF".into());
        println!(
            "  {:<16} {}  black {:.1}/{:.1}/{:.1}  read noise {:.1} DN  clip {:.0}/{:.0}/{:.0}",
            f.name, exif, f.black[0], f.black[1], f.black[2], f.read_noise, f.sat[0], f.sat[1], f.sat[2]
        );
    }
}
