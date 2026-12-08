//! AVIF profiles (libavif + libaom / avifenc).
//!
//! Matches `avifenc` upstream defaults:
//! * Default (lossy): `quality = 60` (`-q 60`), `alpha_quality = 100` (`--alpha_q`),
//!   `speed = 6` (`-s 6`, `0` under `--max-compression`), YUV 4:2:0 (4:0:0 for grayscale).
//! * Lossless (`--lossless`, or `-q 100` without `--lossy`): `quality = 100`, `alpha_quality = 100`,
//!   `AVIF_MATRIX_COEFFICIENTS_IDENTITY`, YUV 4:4:4 (4:0:0 for grayscale). 16-bit sources are
//!   refused in lossless mode because AV1 natively supports up to 12 bits per channel.

use super::{Ctx, Encoded, Verification};
use crate::config::{Mode, DEFAULT_AVIF_QUALITY, DEFAULT_AVIF_SPEED, MAX_AVIF_SPEED};
use crate::engines::libavif::{self, AvifOptions};
use crate::errors::{Error, Result};
use crate::image::color::Raster;
use crate::image::metadata::Metadata;

fn default_speed(ctx: &Ctx) -> i32 {
    let s = ctx.settings;
    if let Some(sp) = s.speed {
        sp
    } else if s.max_compression {
        MAX_AVIF_SPEED
    } else {
        DEFAULT_AVIF_SPEED
    }
}

/// Resolves AVIF encoding options matching `avifenc`.
pub fn options(ctx: &Ctx) -> Result<AvifOptions> {
    let s = ctx.settings;
    let speed = default_speed(ctx);
    match s.mode {
        Mode::Lossless => {
            if let Some(q) = s.quality {
                if q < 100.0 {
                    return Err(Error::Invalid(
                        "--quality < 100 cannot be combined with --lossless for AVIF".into(),
                    ));
                }
            }
            Ok(AvifOptions {
                lossless: true,
                quality: 100,
                alpha_quality: 100,
                speed,
                threads: ctx.threads,
                store_metadata: !s.strip_metadata,
            })
        }
        Mode::Lossy => {
            let q = s.quality.unwrap_or(DEFAULT_AVIF_QUALITY).round() as i32;
            if q >= 100 {
                return Err(Error::Invalid(
                    "quality 100 means lossless in AVIF; omit --lossy or use --lossless".into(),
                ));
            }
            Ok(AvifOptions {
                lossless: false,
                quality: q.clamp(0, 99),
                alpha_quality: s.alpha_quality.unwrap_or(100),
                speed,
                threads: ctx.threads,
                store_metadata: !s.strip_metadata,
            })
        }
        Mode::Default => {
            let q = s.quality.unwrap_or(DEFAULT_AVIF_QUALITY).round() as i32;
            let lossless = q >= 100;
            Ok(AvifOptions {
                lossless,
                quality: q.clamp(0, 100),
                alpha_quality: if lossless { 100 } else { s.alpha_quality.unwrap_or(100) },
                speed,
                threads: ctx.threads,
                store_metadata: !s.strip_metadata,
            })
        }
    }
}

pub fn encode(ctx: &Ctx, r: &Raster, meta: &Metadata) -> Result<Encoded> {
    if r.is_cmyk {
        return Err(Error::Unsupported("CMYK sources cannot be converted to AVIF".into()));
    }
    let o = options(ctx)?;
    let mut notes = Vec::new();
    if r.depth() == 16 {
        if o.lossless {
            return Err(Error::LossyRequired(
                "AVIF natively supports up to 12 bits per channel: a 16-bit source cannot be converted losslessly (omit --lossless, or use --format png/jxl)"
                    .into(),
            ));
        }
        notes.push("16-bit samples reduced to 10-bit for AVIF".into());
    }
    let mut m = meta.clone();
    m.apply_strip(ctx.settings.strip_metadata, ctx.settings.strip_icc);
    let bytes = libavif::encode(r, &m, &o)?;
    let settings = format!(
        "libavif {}: lossless={} quality={} alpha_q={} speed={} threads={}",
        libavif::version(),
        o.lossless,
        o.quality,
        o.alpha_quality,
        o.speed,
        o.threads
    );
    Ok(Encoded { bytes, lossless: o.lossless, settings, notes })
}

pub fn verify(ctx: &Ctx, expected: &Raster, out: &[u8], was_lossless: bool) -> Result<Verification> {
    // keep_orientation: compare the stored pixels, not the displayed (rotated) ones.
    let dec = libavif::decode(out, ctx.settings.max_pixels, ctx.threads, true)?;
    if dec.raster.width != expected.width || dec.raster.height != expected.height {
        return Err(Error::Verification("output dimensions differ from the source".into()));
    }
    if !was_lossless {
        return Ok(Verification::DecodableOnly);
    }
    if !dec.raster.pixels_equal(expected) {
        return Err(Error::Verification("decoded AVIF samples differ from the source samples".into()));
    }
    Ok(Verification::PixelIdentical)
}
