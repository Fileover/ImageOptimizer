//! libavif engine (public C API backed by static libaom for AV1 encode + decode).

use super::ffi::*;
use super::{borrowed_image, decoded_from, map_rc};
use crate::errors::Result;
use crate::image::color::Raster;
use crate::image::decoder::Decoded;
use crate::image::metadata::{set_exif_orientation, Metadata};
use crate::image::resize::apply_orientation;
use std::ffi::CStr;

#[derive(Clone, Debug)]
pub struct AvifOptions {
    pub lossless: bool,
    /// Color quality 0..=100 (100 = lossless; avifenc default: 60).
    pub quality: i32,
    /// Alpha quality 0..=100 (avifenc default: 100).
    pub alpha_quality: i32,
    /// Encoder speed 0..=10 (0 = slowest/best, 10 = fastest; avifenc default: 6).
    pub speed: i32,
    pub threads: i32,
    pub store_metadata: bool,
}

pub fn version() -> String {
    // SAFETY: returns a static NUL-terminated string from libavif.
    let v = unsafe { CStr::from_ptr(shim_avif_version()) }.to_string_lossy().into_owned();
    let mut codecs = [0u8; 256];
    // SAFETY: writes a NUL-terminated string into `codecs`.
    unsafe { shim_avif_codec_versions(codecs.as_mut_ptr() as *mut std::os::raw::c_char, codecs.len()) };
    let end = codecs.iter().position(|&b| b == 0).unwrap_or(codecs.len());
    let c = String::from_utf8_lossy(&codecs[..end]);
    if c.is_empty() {
        v
    } else {
        format!("{v} ({c})")
    }
}

pub fn encode(raster: &Raster, meta: &Metadata, o: &AvifOptions) -> Result<Vec<u8>> {
    let img = borrowed_image(raster, meta);
    let p = AvifParams {
        lossless: o.lossless as i32,
        quality: o.quality,
        alpha_quality: o.alpha_quality,
        speed: o.speed,
        threads: o.threads,
        store_metadata: o.store_metadata as i32,
    };
    let mut out = OwnedBuffer::new();
    let mut err = ErrBuf::new();
    // SAFETY: all pointers are valid for the duration of the call.
    let rc = unsafe { shim_avif_encode(&img, &p, &mut out.0, err.as_mut_ptr()) };
    if rc != IO_OK {
        return Err(map_rc("libavif", rc, &err));
    }
    Ok(out.to_vec())
}

/// `keep_orientation = false` applies irot/imir (or EXIF) orientation so decoded pixels are
/// upright and resets EXIF orientation to 1; `keep_orientation = true` returns stored samples.
pub fn decode(data: &[u8], max_pixels: u64, threads: i32, keep_orientation: bool) -> Result<Decoded> {
    let mut img = OwnedImage::new();
    let mut err = ErrBuf::new();
    let mut box_orient: std::os::raw::c_int = 1;
    // SAFETY: `data` is valid for `len` bytes; `out`/`err`/`box_orient` are valid for writes.
    let rc = unsafe {
        shim_avif_decode(
            data.as_ptr(),
            data.len(),
            max_pixels,
            threads,
            &mut box_orient,
            &mut img.0,
            err.as_mut_ptr(),
        )
    };
    if rc != IO_OK {
        return Err(map_rc("libavif", rc, &err));
    }
    let mut d = decoded_from(&img)?;
    if !keep_orientation {
        let orient = if (2..=8).contains(&box_orient) {
            box_orient as u16
        } else {
            d.metadata.orientation()
        };
        if orient >= 2 {
            d.raster = apply_orientation(&d.raster, orient)?;
        }
        if let Some(e) = d.metadata.exif.as_mut() {
            set_exif_orientation(e, 1);
        }
    }
    Ok(d)
}
