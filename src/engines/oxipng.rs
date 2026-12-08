//! OxiPNG engine (library API) with Zopfli deflate.

use crate::errors::{Error, Result};
use crate::image::color::{Raster, Samples};
use crate::image::identification::apng_info;
use crate::image::metadata::Metadata;
use oxipng::{indexset, BitDepth, ColorType, Deflater, Options, RawImage, StripChunks, ZopfliOptions};
use std::num::NonZeroU64;

#[derive(Clone, Debug)]
pub struct PngOptions {
    /// Preset 0..=6 (`oxipng -o`); 6 is the highest (`Options::max_compression`).
    pub preset: u8,
    pub zopfli: bool,
    /// Zopfli `iteration_count` (`--zi`). The API has no upper bound.
    pub zopfli_iterations: u64,
    /// Zopfli `iterations_without_improvement` (`--ziwi`); `None` = unlimited.
    pub zopfli_no_improvement: Option<u64>,
    /// Optimize RGB values of fully transparent pixels (`oxipng --alpha`).
    pub optimize_alpha: bool,
    pub strip_metadata: bool,
    pub strip_icc: bool,
    /// Upper bound for inflated image data (protects against decompression bombs).
    pub max_decompressed: Option<usize>,
}

pub fn version() -> String {
    // Kept in sync with Cargo.toml / native/dependencies.json.
    "10.2.1".to_string()
}

pub fn to_oxipng_options(o: &PngOptions) -> Options {
    let mut opts = Options::from_preset(o.preset);
    // Preserve exact RGB under alpha=0 unless --optimize-alpha was requested, and never scale 16-bit samples.
    opts.optimize_alpha = o.optimize_alpha;
    opts.scale_16 = false;
    opts.force = false;
    opts.fix_errors = false;
    opts.max_decompressed_size = o.max_decompressed;
    if o.zopfli {
        opts.deflater = Deflater::Zopfli(ZopfliOptions {
            iteration_count: NonZeroU64::new(o.zopfli_iterations.max(1)).unwrap(),
            iterations_without_improvement: o
                .zopfli_no_improvement
                .and_then(NonZeroU64::new)
                .unwrap_or(NonZeroU64::MAX),
            ..Default::default()
        });
    }
    opts.strip = match (o.strip_metadata, o.strip_icc) {
        (false, false) => StripChunks::None,
        (true, false) => StripChunks::Safe,
        (false, true) => StripChunks::Strip(indexset! {*b"iCCP"}),
        (true, true) => StripChunks::Keep(indexset! {*b"cICP", *b"sRGB", *b"pHYs", *b"acTL", *b"fcTL", *b"fdAT"}),
    };
    opts
}

/// Optimizes a PNG in memory. APNG input is preserved: if the optimized output lost any
/// animation information the call fails instead of returning a static image.
pub fn optimize(data: &[u8], o: &PngOptions) -> Result<Vec<u8>> {
    let opts = to_oxipng_options(o);
    let out = oxipng::optimize_from_memory(data, &opts).map_err(|e| Error::codec("oxipng", e.to_string()))?;
    if let Some(before) = apng_info(data) {
        match apng_info(&out) {
            Some(after) if after == before => {}
            _ => {
                return Err(Error::Verification(
                    "APNG animation information was not preserved by oxipng; original kept".into(),
                ))
            }
        }
    }
    Ok(out)
}

/// Encodes and optimizes raw pixels directly with OxiPNG, skipping an intermediate PNG pass.
pub fn encode_raw(raster: &Raster, meta: &Metadata, o: &PngOptions) -> Result<Vec<u8>> {
    if raster.is_cmyk {
        return Err(Error::Unsupported("CMYK images cannot be written as PNG".into()));
    }
    let color = match raster.channels {
        1 => ColorType::Grayscale { transparent_shade: None },
        2 => ColorType::GrayscaleAlpha,
        3 => ColorType::RGB { transparent_color: None },
        4 => ColorType::RGBA,
        c => return Err(Error::Invalid(format!("unsupported PNG channel count {c}"))),
    };
    let (depth, data) = match &raster.samples {
        Samples::U8(v) => (BitDepth::Eight, v.clone()),
        Samples::U16(v) => {
            let mut be = Vec::new();
            be.try_reserve_exact(v.len() * 2)
                .map_err(|_| Error::Limit("out of memory while building PNG data".into()))?;
            for &s in v {
                be.extend_from_slice(&s.to_be_bytes());
            }
            (BitDepth::Sixteen, be)
        }
    };
    let mut raw = RawImage::new(raster.width, raster.height, color, depth, data)
        .map_err(|e| Error::codec("oxipng", e.to_string()))?;
    if let Some(icc) = &meta.icc {
        raw.add_icc_profile(icc);
    }
    if let Some(exif) = &meta.exif {
        raw.add_png_chunk(*b"eXIf", exif.clone());
    }
    if let Some(xmp) = &meta.xmp {
        if std::str::from_utf8(xmp).is_ok() {
            // Uncompressed PNG iTXt: keyword\0 + comp_flag(0) + comp_method(0) + lang\0 + translated\0 + UTF-8 text.
            let mut itxt = Vec::with_capacity(b"XML:com.adobe.xmp".len() + 5 + xmp.len());
            itxt.extend_from_slice(b"XML:com.adobe.xmp\0\0\0\0\0");
            itxt.extend_from_slice(xmp);
            raw.add_png_chunk(*b"iTXt", itxt);
        }
    }
    let opts = to_oxipng_options(o);
    raw.create_optimized_png(&opts).map_err(|e| Error::codec("oxipng", e.to_string()))
}
