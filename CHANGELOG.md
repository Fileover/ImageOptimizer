# Changelog

## 0.2.1 — 2026-12-16
* Added dual Windows x64 release builds in CI and GitHub Releases:
  * **AVX2 (`x86-64-v3`, recommended):** standalone 100% static MinGW-w64 UCRT GCC build (`libstdc++`, `libgcc`,
    `libwinpthread`, and all codecs linked statically; uses Windows 10/11 built-in UCRT) — **~11–35% faster**
    across JXL (`libjxl`/`brotli`), PNG (`oxipng`/`zopfli`/`libdeflate`), and AVIF with byte-identical output.
  * **Standard (`x86-64`, portable):** standalone MSVC / Clang-CL 22 + 2-stage Rust LLVM PGO build with static
    `/MT` CRT for maximum compatibility on older CPUs without AVX2.
* Added `scripts/build-mingw.ps1`, `-ClangCl` / `-CpuProfile` / `-Pgo` options in `scripts/build.ps1`, static MinGW
  linking support and native cache reuse in `build.rs`, and `-AllowWindowsCrt` mode in `scripts/verify-build.ps1`.
* Returned `std::process::ExitCode` from `main()` instead of calling `std::process::exit()` so CRT `atexit` hooks
  (including LLVM PGO profile flushing) run cleanly on exit.

## 0.2.0 — 2026-12-08
* Added native static AVIF decode and encode support via `libavif` 1.4.2 + `libaom` 3.14.1 (zero external DLLs).
* Added ISO BMFF `ftyp` (`avif`/`avis`) signature detection with 8/10/12-bit still image decoding, animated AVIF
  refusal, ICC/EXIF/XMP preservation, and `irot`/`imir` ↔ EXIF orientation mapping.
* Added `--format avif` output engine following `avifenc` defaults (`-q 60`, `--qalpha 100`, `--speed 6`), plus
  `-s`/`--speed 0..10`, `--qalpha`, `--max-compression` (`speed=0`), and strict `--lossless` / `-q 100`
  (`YUV444` + `IDENTITY` for color, `YUV400` + `BT601` for monochrome, with zero-allocation pixel verification).
* Updated documentation, third-party license notices (libavif BSD-2-Clause, AOM BSD-2-Clause + AOM Patent License
  1.0), CI caches, and standalone verification checks.

## 0.1.1 — 2026-12-08
* Fixed OxiPNG thread pool starvation in single-file and low-`--jobs` runs: the Rayon pool is now sized to
  `active_jobs × threads` while keeping at most `active_jobs` files in flight, dramatically speeding up PNG
  `--max-compression` (`--opt 6` + Zopfli) with byte-identical output.
* Added LPT (largest-first) dynamic work scheduling for multi-file batches while preserving deterministic discovery
  order in reports, and skipped OS memory polling when job count is 1 or explicitly fixed.
* Eliminated intermediate RGBA16 buffer allocations during lossless pixel verification across PNG, JPEG XL, and WebP,
  and skipped verifying discarded outputs when `KeptOriginal` applies.
* Encoded non-PNG → PNG conversions directly via `oxipng::RawImage` instead of writing and re-decoding an
  intermediate PNG.
* Skipped creating a `JxlThreadParallelRunner` in `shim_jxl.c` when `threads == 1`.
* Enabled fat LTO for release builds, added opt-in host CPU tuning (`scripts/build.ps1 -NativeCpu` /
  `IMAGEOPTIMIZER_CPU=native|avx2`; default builds remain portable), and fixed Windows MinGW-w64 builds.

## 0.1.0 — 2026-11-23
* First release: JPEG XL, WebP, JPEG and PNG engines linked statically (libjxl 0.13.0, libwebp 1.6.0,
  MozJPEG 4.1.5 + jpegoptim 1.5.6 core, OxiPNG 10.2.1/Zopfli).
* Running `ImageOptimizer` with no arguments prints version, linked engines, usage, and common examples.
* Canonical CLI invocation `ImageOptimizer [OPTIONS] <INPUT> <OUTPUT>` matching exact upstream tool defaults and flags:
  `cjxl` (`-d`, `-e`, `--allow_expert_options`, `--brotli_effort`, `--lossless_jpeg`; default `d=1.0, e=7, brotli=9`),
  `cwebp` (`-q`, `-m`, `--lossless-preset`, `--alpha_q`, `--exact`, `--sharp_yuv`; default `q=75, m=4`),
  `jpegoptim` (`--max`, `--all-progressive`, `--all-normal`, `--strip-all`; lossless default + smart fallback),
  MozJPEG `cjpeg` (`q=75` progressive/trellis), and `oxipng` (`--opt 0-6|max`, `-z`/`--zopfli`, `--zi`, `--ziwi`,
  `-a`/`--alpha`; default `--opt 2` libdeflate).
* Added `--max-compression` (`--best`) preset to enable maximum compression effort across all codecs in one flag.
* Downscale-only resizing (`--resize 256x256`, `256x`, `x256`, `256x256!`) with selectable resampling filter
  (`--resize-filter`, default `lanczos3`), premultiplied-alpha handling, and EXIF orientation normalization; never
  upscales and keeps lossless bitstream fast paths for images already within bounds.
* Direct single-file input/output support (positional `INPUT OUTPUT` or `-i`/`-o`) with automatic target format
  inference from the output extension, plus batch directory processing.
* `--jobs/--threads` scheduler, opt-in CSV/JSON reports (`--report`; disabled by default), per-stage timings, JSON
  config, tracing logs.
* PowerShell 7 build/verify scripts and GitHub Actions CI workflow (Windows x64 static release build + Linux test suite).
