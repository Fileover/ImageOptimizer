mod common;
use common::*;
use clap::Parser;
use image_optimizer::cli::Cli;
use image_optimizer::config::Settings;
use image_optimizer::engines::libavif::{self, AvifOptions};
use image_optimizer::formats::{avif, Verification};
use image_optimizer::image::color::Samples;

fn lossless_opts() -> AvifOptions {
    AvifOptions { lossless: true, quality: 100, alpha_quality: 100, speed: 10, threads: 1, store_metadata: true }
}

#[test]
fn lossless_roundtrip_is_pixel_exact_for_all_8bit_layouts() {
    for ch in [1, 2, 3, 4] {
        let r = pattern(37, 29, ch, 8);
        let bytes = libavif::encode(&r, &Default::default(), &lossless_opts()).unwrap();
        let d = libavif::decode(&bytes, 1 << 26, 1, true).unwrap();
        assert_eq!((d.raster.width, d.raster.height), (37, 29), "ch={ch}");
        assert!(d.raster.pixels_equal(&r), "ch={ch}: lossless AVIF must roundtrip pixel-exact");
    }
}

#[test]
fn hidden_rgb_under_transparent_pixels_survives_lossless() {
    let mut r = pattern(16, 16, 4, 8);
    if let Samples::U8(v) = &mut r.samples {
        for px in v.chunks_mut(4).step_by(3) {
            px[3] = 0;
        }
    }
    let bytes = libavif::encode(&r, &Default::default(), &lossless_opts()).unwrap();
    let d = libavif::decode(&bytes, 1 << 26, 1, true).unwrap();
    assert!(d.raster.pixels_equal(&r));
}

#[test]
fn metadata_and_orientation_are_preserved() {
    let r = pattern(20, 10, 3, 8);
    let mut meta = metadata(6);
    meta.icc = image_optimizer::engines::mozjpeg::decode(&fixture("baseline_meta.jpg"), 1 << 26).unwrap().metadata.icc;
    let bytes = libavif::encode(&r, &meta, &lossless_opts()).unwrap();

    // Stored pixels are un-rotated (keep_orientation = true).
    let stored = libavif::decode(&bytes, 1 << 26, 1, true).unwrap();
    assert_eq!((stored.raster.width, stored.raster.height), (20, 10));
    assert!(stored.raster.pixels_equal(&r));
    assert!(stored.metadata.icc.is_some(), "ICC preserved");
    assert!(stored.metadata.exif.is_some(), "EXIF preserved");
    assert!(
        stored.metadata.xmp.as_deref().map(|x| x.windows(8).any(|w| w == b"UnitTest")).unwrap_or(false),
        "XMP preserved"
    );

    // Upright decode (keep_orientation = false) applies orientation 6 (90 deg CW): dimensions swap.
    let shown = libavif::decode(&bytes, 1 << 26, 1, false).unwrap();
    assert_eq!((shown.raster.width, shown.raster.height), (10, 20));
    assert_eq!(shown.metadata.orientation(), 1, "EXIF orientation reset after rotation");
}

#[test]
fn sixteen_bit_is_reduced_in_lossy_and_refused_in_lossless() {
    let r16 = pattern(24, 16, 3, 16);
    let lossy = settings(&["--speed", "10"]);
    let enc = avif::encode(&ctx(&lossy), &r16, &Default::default()).unwrap();
    assert!(!enc.lossless);
    assert!(enc.notes.iter().any(|n| n.contains("10-bit")));
    assert_eq!(avif::verify(&ctx(&lossy), &r16, &enc.bytes, enc.lossless).unwrap(), Verification::DecodableOnly);
    // Decoded 10-bit AVIF surfaces as 16-bit raster to avoid precision loss on conversion.
    let dec = libavif::decode(&enc.bytes, 1 << 26, 1, true).unwrap();
    assert_eq!(dec.raster.depth(), 16);

    let ll = settings(&["--lossless", "--speed", "10"]);
    assert!(avif::encode(&ctx(&ll), &r16, &Default::default()).is_err());
}

#[test]
fn avifenc_defaults_and_max_compression_match_upstream() {
    let def = settings(&[]);
    let o_def = avif::options(&ctx(&def)).unwrap();
    assert!(!o_def.lossless);
    assert_eq!(o_def.quality, 60);
    assert_eq!(o_def.alpha_quality, 100);
    assert_eq!(o_def.speed, 6);

    let mc = settings(&["--max-compression"]);
    let o_mc = avif::options(&ctx(&mc)).unwrap();
    assert_eq!(o_mc.speed, 0);

    let ll = settings(&["--lossless"]);
    let o_ll = avif::options(&ctx(&ll)).unwrap();
    assert!(o_ll.lossless);
    assert_eq!(o_ll.quality, 100);
    assert_eq!(o_ll.alpha_quality, 100);

    let q100 = settings(&["-q", "100"]);
    assert!(avif::options(&ctx(&q100)).unwrap().lossless);

    let bad_lossy = settings(&["--lossy", "-q", "100"]);
    assert!(avif::options(&ctx(&bad_lossy)).is_err());

    let bad_ll = Cli::parse_from(["ImageOptimizer", "--lossless", "-q", "80", "--format", "avif", "in.png", "out.avif"]);
    assert!(Settings::resolve(&bad_ll).is_err());

    let bad_speed = Cli::parse_from(["ImageOptimizer", "--speed", "11", "in.png", "out.avif"]);
    assert!(Settings::resolve(&bad_speed).is_err());
}

#[test]
fn lossy_is_smaller_and_decodable() {
    let r = pattern(64, 64, 3, 8);
    let lossless = libavif::encode(&r, &Default::default(), &lossless_opts()).unwrap();
    let s = settings(&["-q", "50", "--speed", "10"]);
    let enc = avif::encode(&ctx(&s), &r, &Default::default()).unwrap();
    assert!(!enc.lossless);
    assert!(enc.bytes.len() < lossless.len());
    assert_eq!(avif::verify(&ctx(&s), &r, &enc.bytes, enc.lossless).unwrap(), Verification::DecodableOnly);
}

#[test]
fn corrupt_and_truncated_input_return_errors() {
    let bytes = libavif::encode(&pattern(32, 32, 3, 8), &Default::default(), &lossless_opts()).unwrap();
    assert!(libavif::decode(&bytes[..bytes.len() / 2], 1 << 26, 1, true).is_err());
    assert!(libavif::decode(b"\x00\x00\x00\x10ftypavifnotvalid", 1 << 26, 1, true).is_err());
}

#[test]
fn pixel_limit_is_enforced() {
    let bytes = libavif::encode(&pattern(64, 64, 3, 8), &Default::default(), &lossless_opts()).unwrap();
    assert!(libavif::decode(&bytes, 100, 1, true).is_err());
}
