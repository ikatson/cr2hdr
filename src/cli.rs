//! Command line arguments and file naming.

use anyhow::{bail, Context, Result};
use clap::Parser;
use std::path::{Path, PathBuf};

#[derive(Parser)]
#[command(version, about = "Convert one raw file to linear EXR, or merge an exposure bracket into one HDR EXR")]
pub struct Args {
    /// Raw files (CR2, ...). One file = plain conversion, several = HDR merge. Wildcards allowed.
    #[arg(required = true)]
    pub inputs: Vec<PathBuf>,
    /// Output EXR. Default: next to the first input, e.g. IMG_9200.exr or IMG_9200-9209.exr
    #[arg(short, long)]
    pub output: Option<PathBuf>,
    /// Exposure shift in stops applied to the output
    #[arg(long, default_value_t = 0.0, allow_hyphen_values = true)]
    pub ev: f32,
    /// Half-size output: average each 2x2 Bayer block instead of demosaicing
    #[arg(long)]
    pub half: bool,
    /// Write 32-bit float instead of half float
    #[arg(long)]
    pub float32: bool,
    /// White balance multipliers instead of the camera's as-shot ones
    #[arg(long, num_args = 3, value_names = ["R", "G", "B"])]
    pub wb: Option<Vec<f32>>,
    /// Use EXIF exposure ratios instead of measuring them from the images
    #[arg(long)]
    pub exif_ratios: bool,
}

impl Args {
    /// Parses the command line and expands wildcards in the inputs
    /// (Windows shells leave that to the program).
    pub fn parse_expanded() -> Result<Args> {
        let mut args = Args::parse();
        let mut inputs = Vec::new();
        for p in &args.inputs {
            let s = p.to_string_lossy();
            if s.contains(['*', '?', '[']) {
                let mut hits: Vec<PathBuf> = glob::glob(&s)
                    .with_context(|| format!("bad pattern {s}"))?
                    .filter_map(|r| r.ok())
                    .collect();
                if hits.is_empty() {
                    bail!("no files match {s}");
                }
                hits.sort();
                inputs.extend(hits);
            } else {
                inputs.push(p.clone());
            }
        }
        args.inputs = inputs;
        Ok(args)
    }

    /// The output path: `--output`, or one derived from the input names.
    pub fn output_path(&self) -> PathBuf {
        self.output.clone().unwrap_or_else(|| default_output(&self.inputs))
    }
}

/// `IMG_9205.CR2` -> `IMG_9205.exr`; `IMG_9200.CR2 .. IMG_9209.CR2` -> `IMG_9200-9209.exr`.
fn default_output(inputs: &[PathBuf]) -> PathBuf {
    let stem = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let first = stem(&inputs[0]);
    let name = if inputs.len() == 1 {
        first
    } else {
        let last = stem(&inputs[inputs.len() - 1]);
        let (first_prefix, _) = split_trailing_digits(&first);
        let (last_prefix, last_digits) = split_trailing_digits(&last);
        if first_prefix == last_prefix && !last_digits.is_empty() {
            format!("{first}-{last_digits}")
        } else {
            format!("{first}-{last}")
        }
    };
    inputs[0].with_file_name(format!("{name}.exr"))
}

fn split_trailing_digits(s: &str) -> (&str, &str) {
    let digits = s.chars().rev().take_while(|c| c.is_ascii_digit()).count();
    s.split_at(s.len() - digits)
}
