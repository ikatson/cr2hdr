# cr2hdr

Camera raw files (CR2, and anything else [rawloader](https://crates.io/crates/rawloader) decodes) to linear OpenEXR, for viewing on an HDR display or further processing.

- **One file** → plain conversion: black subtraction, white balance, demosaic, camera RGB → linear Rec.709 (sRGB primaries).
- **Several files** (an exposure bracket) → merged into one HDR image in the raw domain, then the same steps.

No tone curve, no highlight reconstruction, no clamping of out-of-gamut colors: the EXR holds scene-linear values.

Background, with a worked example on a real bracket: [From photons to nits](https://ikatson.github.io/cr2hdr/) (best viewed in Chrome or Edge on an HDR display).

## Install

```sh
git clone https://github.com/ikatson/cr2hdr
cargo install --path cr2hdr
```

## Use

```sh
cr2hdr IMG_9205.CR2                      # -> IMG_9205.exr next to it
cr2hdr IMG_9200.CR2 IMG_9201.CR2 ...     # -> IMG_9200-9201.exr (HDR merge)
cr2hdr IMG_920*.CR2                      # wildcards are expanded by cr2hdr itself (handy on Windows)
cr2hdr *.CR2 -o out.exr --ev 3           # output name, brighten 3 stops
```

| Option | |
|---|---|
| `-o, --output` | output path |
| `--ev` | exposure shift in stops |
| `--half` | half-size output: average each 2x2 Bayer block instead of demosaicing |
| `--float32` | write 32-bit float (default: half float) |
| `--wb R G B` | white balance multipliers instead of the camera's as-shot ones |
| `--exif-ratios` | trust EXIF exposure ratios instead of measuring them |

Output scale: 1.0 = clip level of the middle exposure of the bracket (of the file itself for a single input).

Example run on a 10-frame bracket:

```
Canon EOS Rebel T2i 5344x3516, active area 5196x3462, CFA GBRG
  IMG_9209.CR2     1/640.0000 f/3.500 ISO 100    black 2048.6/2048.4/2048.2  read noise 5.9 DN  clip 13583/13584/13583
  ...
  IMG_9200.CR2     1/0.0333 f/3.500 ISO 100    black 2050.6/2049.6/2049.3  read noise 6.7 DN  clip 13585/13584/13584
  ratio IMG_9209.CR2 -> IMG_9208.CR2: measured +1.623 EV from 81306 px  EXIF +1.678 EV, diff -0.055 EV
  ...
  reference (1.0 = its clip level): IMG_9204.CR2, total span 14.7 EV
  luminance p0.1=1.2500e-3 median=0.0401 p99=6.2529 max=8.5117 (~12.7 stops p0.1..max)
wrote IMG_9200-9209.exr (5196x3462, half, linear Rec.709) in 0.8s
```

## How the merge works

Per frame:
- **Black level** is measured from the sensor's masked border pixels, per CFA color.
- **Clip point** is detected from the pile-up at the top of the histogram. Frames where nothing clips borrow it from frames that do (the decoder's nominal white level is often wrong).
- **Exposure ratios** are measured from the images: the median per-pixel ratio, over pixels selected by the brighter frame alone (unclipped, and with enough expected signal in the darker one). Selecting on the brighter frame only keeps the median unbiased even for frames many stops apart. EXIF is the starting guess and a sanity check, with a warning past 0.5 EV of disagreement: nominal shutter speeds are rounded, and light can change during a long bracket.

Per 2x2 Bayer block, in white-balanced units: weighted average of `signal / relative_exposure` over the frames, weight `relative_exposure²` (inverse read-noise variance), faded to zero as the block's brightest pixel goes from 80 % to 95 % of clip. All four colors of a block switch frames together, so transitions don't produce color fringes. Blocks clipped even in the shortest frame take that frame's value and are clipped neutral.

Simple ghost handling: a clipped pixel proves the true brightness is at least the clip level. If the merged value of such a pixel is well below it, the frames disagree (something moved, or flare around a bright edge), and the block takes the view of the shortest frame that clipped there, with its clipped pixels set to neutral white. Otherwise the short frame's amplified noise would show up as speckle along such edges.

Then: [Malvar-He-Cutler](https://www.microsoft.com/en-us/research/publication/high-quality-linear-interpolation-for-demosaicing-of-bayer-patterned-color-images/) demosaic, camera → XYZ → Rec.709 using rawloader's color matrix, orientation from the file, EXR with Rec.709 chromaticities.

## Code layout

| Module | |
|---|---|
| `main.rs` | the pipeline, start to finish |
| `cli.rs` | arguments, wildcard expansion, output naming |
| `frame.rs` | decoding a file; black level, clip point, EXIF |
| `exposure.rs` | ordering the bracket, measuring exposure ratios |
| `merge.rs` | the raw-domain merge |
| `color.rs` | white balance, camera RGB → Rec.709 |
| `demosaic.rs` | Malvar-He-Cutler and 2x2 binning |
| `orient.rs` | rotation / flip from the orientation tag |
| `output.rs` | EXR writing, statistics |

## Limitations

- No alignment: shoot the bracket on a tripod.
- Only the simple ghost handling above: things that move between frames can still double.
- The camera must be in rawloader's database (no CR3).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your option.
