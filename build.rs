//! Build script: builds the pinned upstream codec sources as *static* libraries and compiles
//! the C shims that wrap them.
//!
//! Sources live in `native/` (see `native/dependencies.json` for the pinned tags/commits):
//!   native/libwebp    webmproject/libwebp   (BSD-3-Clause)
//!   native/libjxl     libjxl/libjxl         (BSD-3-Clause, + bundled brotli/highway/skcms)
//!   native/libjpeg    mozilla/mozjpeg       (IJG / BSD-3 / zlib)
//!   native/jpegoptim  tjko/jpegoptim        (GPL-3.0-or-later) - only jpegmarker.c is compiled;
//!                                            the optimization core is adapted in native/shims.
//!   native/aom        aomedia/aom           (BSD-2-Clause, AV1 codec for libavif)
//!   native/libavif    AOMediaCodec/libavif  (BSD-2-Clause)
//!
//! Nothing here downloads anything: run scripts/bootstrap.ps1 (or the git commands in
//! BUILDING.md) first. No external codec DLL/EXE is produced or required.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let native = manifest.join("native");
    let target_env = env::var("CARGO_CFG_TARGET_ENV").unwrap_or_default();
    let target_os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let is_msvc = target_env == "msvc";

    for sub in ["libwebp", "libjxl", "libjpeg", "jpegoptim", "aom", "libavif"] {
        let dir = native.join(sub);
        if !dir.join("CMakeLists.txt").exists() && sub != "jpegoptim" {
            panic!(
                "missing upstream sources: {} (run scripts/bootstrap.ps1 to fetch the pinned versions)",
                dir.display()
            );
        }
    }
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=native/shims");
    println!("cargo:rerun-if-changed=native/dependencies.json");
    println!("cargo:rerun-if-env-changed=IMAGEOPTIMIZER_CPU");
    println!("cargo:rerun-if-env-changed=IMAGEOPTIMIZER_NATIVE_CACHE_DIR");
    println!("cargo:rerun-if-env-changed=IMAGEOPTIMIZER_STATIC_MINGW");
    println!("cargo:rerun-if-env-changed=CC");
    println!("cargo:rerun-if-env-changed=CXX");

    let cpu_flag = native_cpu_flag(is_msvc);

    // ---------------------------------------------------------------- MozJPEG
    let moz = cmake_static("mozjpeg", &native.join("libjpeg"), is_msvc, |c| {
        c.define("ENABLE_SHARED", "OFF")
            .define("ENABLE_STATIC", "ON")
            .define("WITH_TURBOJPEG", "OFF")
            .define("PNG_SUPPORTED", "OFF")
            .define("WITH_JAVA", "OFF")
            // Arithmetic *decoding* lets the optimizer read such files; we never write them.
            .define("WITH_ARITH_DEC", "ON")
            .define("WITH_ARITH_ENC", "OFF")
            // SIMD is used when NASM is available, otherwise falls back to portable C.
            .define("REQUIRE_SIMD", "OFF")
            // Static CRT (/MT) on MSVC so no VC++ redistributable is required.
            .define("WITH_CRT_DLL", "OFF");
    });

    // ---------------------------------------------------------------- libwebp
    let webp = cmake_static("libwebp", &native.join("libwebp"), is_msvc, |c| {
        c.define("WEBP_BUILD_ANIM_UTILS", "OFF")
            .define("WEBP_BUILD_CWEBP", "OFF")
            .define("WEBP_BUILD_DWEBP", "OFF")
            .define("WEBP_BUILD_GIF2WEBP", "OFF")
            .define("WEBP_BUILD_IMG2WEBP", "OFF")
            .define("WEBP_BUILD_VWEBP", "OFF")
            .define("WEBP_BUILD_WEBPINFO", "OFF")
            .define("WEBP_BUILD_WEBPMUX", "OFF")
            .define("WEBP_BUILD_EXTRAS", "OFF")
            .define("WEBP_BUILD_LIBWEBPMUX", "ON")
            .define("WEBP_USE_THREAD", "ON");
    });

    // ----------------------------------------------------------------- libjxl
    let jxl = cmake_static("libjxl", &native.join("libjxl"), is_msvc, |c| {
        c.define("BUILD_TESTING", "OFF")
            .define("JPEGXL_STATIC", "ON")
            .define("JPEGXL_ENABLE_TOOLS", "OFF")
            .define("JPEGXL_ENABLE_DEVTOOLS", "OFF")
            .define("JPEGXL_ENABLE_DOXYGEN", "OFF")
            .define("JPEGXL_ENABLE_MANPAGES", "OFF")
            .define("JPEGXL_ENABLE_BENCHMARK", "OFF")
            .define("JPEGXL_ENABLE_EXAMPLES", "OFF")
            .define("JPEGXL_ENABLE_JNI", "OFF")
            .define("JPEGXL_ENABLE_SJPEG", "OFF")
            .define("JPEGXL_ENABLE_OPENEXR", "OFF")
            .define("JPEGXL_ENABLE_JPEGLI", "OFF")
            .define("JPEGXL_ENABLE_VIEWERS", "OFF")
            .define("JPEGXL_ENABLE_PLUGINS", "OFF")
            .define("JPEGXL_ENABLE_TRANSCODE_JPEG", "ON")
            .define("JPEGXL_ENABLE_BOXES", "ON")
            .define("JPEGXL_ENABLE_SKCMS", "ON")
            .define("JPEGXL_BUNDLE_SKCMS", "ON")
            .define("JPEGXL_BUNDLE_LIBPNG", "OFF")
            .define("JPEGXL_FORCE_SYSTEM_BROTLI", "OFF")
            .define("JPEGXL_FORCE_SYSTEM_HWY", "OFF")
            .define("JPEGXL_WARNINGS_AS_ERRORS", "OFF");
    });

    // -------------------------------------------------------------- aom + libavif
    let perl_exe = find_perl();
    let has_asm = find_in_path("nasm").is_some() || find_in_path("yasm").is_some();
    let aom = cmake_static("aom", &native.join("aom"), is_msvc, |c| {
        c.define("ENABLE_DOCS", "0")
            .define("ENABLE_EXAMPLES", "0")
            .define("ENABLE_TESTDATA", "0")
            .define("ENABLE_TESTS", "0")
            .define("ENABLE_TOOLS", "0")
            .define("CONFIG_LIBYUV", "0")
            .define("CONFIG_WEBM_IO", "0")
            .define("CONFIG_AV1_DECODER", "1")
            .define("CONFIG_AV1_ENCODER", "1")
            .define("CONFIG_AV1_HIGHBITDEPTH", "1");
        if find_in_path("nasm").is_some() {
            c.define("ENABLE_NASM", "ON");
        } else if !has_asm {
            c.define("AOM_TARGET_CPU", "generic");
        }
        if let Some(p) = &perl_exe {
            c.define("PERL_EXECUTABLE", p);
        }
    });
    let aom_lib = aom
        .libs
        .iter()
        .find(|p| lib_stem(p) == "aom")
        .expect("static library 'aom' was not produced by the native build")
        .clone();

    let avif = cmake_static("libavif", &native.join("libavif"), is_msvc, |c| {
        c.define("AVIF_CODEC_AOM", "SYSTEM")
            .define("AVIF_CODEC_AOM_DECODE", "ON")
            .define("AVIF_CODEC_AOM_ENCODE", "ON")
            .define("AOM_INCLUDE_DIR", aom.out_dir.join("include"))
            .define("AOM_LIBRARY", &aom_lib)
            .define("AVIF_LIBYUV", "OFF")
            .define("AVIF_LIBSHARPYUV", "OFF")
            .define("AVIF_ZLIBPNG", "OFF")
            .define("AVIF_JPEG", "OFF")
            .define("AVIF_LIBXML2", "OFF")
            .define("AVIF_BUILD_APPS", "OFF")
            .define("AVIF_BUILD_TESTS", "OFF")
            .define("AVIF_ENABLE_WERROR", "OFF")
            // Build `avif` directly (outputs avif_internal); avoids merge_static_libs calling `llvm-lib -M` on clang-cl.
            .build_target("avif");
    });

    // ------------------------------------------------------------------ shims
    let mut cc = cc::Build::new();
    cc.warnings(true)
        .include(native.join("shims"))
        .include(native.join("jpegoptim")) // jpegmarker.h
        .include(native.join("libjpeg")) // jpeglib.h, jerror.h
        .include(moz.build_dir.clone()) // generated jconfig.h
        .include(webp.out_dir.join("include"))
        .include(jxl.out_dir.join("include"))
        .include(native.join("libjxl/lib/include"))
        .include(jxl.build_dir.join("lib/include")) // generated jxl/version.h, jxl_export.h
        .include(avif.out_dir.join("include"))
        .include(native.join("libavif/include"))
        .file(native.join("shims/shim_common.c"))
        .file(native.join("shims/shim_webp.c"))
        .file(native.join("shims/shim_jxl.c"))
        .file(native.join("shims/shim_avif.c"))
        .file(native.join("shims/shim_jpeg.c"))
        .file(native.join("shims/shim_jpegoptim.c"))
        .file(native.join("jpegoptim/jpegmarker.c")); // upstream file, unmodified
    cc.define("JXL_STATIC_DEFINE", None);
    cc.define("JXL_THREADS_STATIC_DEFINE", None);
    cc.define("JXL_CMS_STATIC_DEFINE", None);
    if is_msvc {
        cc.static_crt(true);
        cc.define("_CRT_SECURE_NO_WARNINGS", None);
    } else if target_os == "windows" {
        cc.flag("-Wa,-muse-unaligned-vector-move");
    }
    if let Some(flag) = cpu_flag {
        cc.flag(flag);
    }
    cc.compile("io_shims");

    // Link order matters for GNU ld: dependents first, then their dependencies.
    link_named(&jxl.libs, &["jxl_threads", "jxl", "jxl_cms", "skcms"], is_msvc);
    link_named(&jxl.libs, &["brotlienc", "brotlidec", "brotlicommon", "hwy"], is_msvc);
    link_named(&avif.libs, &["avif_internal"], is_msvc);
    link_named(&aom.libs, &["aom"], is_msvc);
    link_named(&webp.libs, &["webpmux", "webpdemux", "webp", "sharpyuv"], is_msvc);
    link_named(&moz.libs, &["jpeg"], is_msvc);

    match target_os.as_str() {
        "linux" | "android" => println!("cargo:rustc-link-lib=stdc++"),
        "windows" if !is_msvc => {
            if env::var("IMAGEOPTIMIZER_STATIC_MINGW").as_deref() == Ok("1") {
                for archive in ["libstdc++.a", "libwinpthread.a"] {
                    if let Some(dir) = gcc_print_lib_dir(archive) {
                        println!("cargo:rustc-link-search=native={}", dir.display());
                    }
                }
                println!("cargo:rustc-link-lib=static=stdc++");
                println!("cargo:rustc-link-lib=static=winpthread");
                println!("cargo:rustc-link-arg=-static-libgcc");
            } else {
                println!("cargo:rustc-link-lib=stdc++");
            }
        }
        "macos" | "ios" => println!("cargo:rustc-link-lib=c++"),
        _ => {} // MSVC: the C++ runtime is linked statically through /MT
    }
}

fn gcc_print_lib_dir(archive: &str) -> Option<PathBuf> {
    let out = Command::new("gcc")
        .arg(format!("-print-file-name={archive}"))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let path = PathBuf::from(String::from_utf8_lossy(&out.stdout).trim());
    if path.is_file() {
        path.parent().map(Path::to_path_buf)
    } else {
        None
    }
}

/// Optional CPU tuning for native C/C++ dependencies via IMAGEOPTIMIZER_CPU=native|avx2|x86-64-v3.
fn native_cpu_flag(is_msvc: bool) -> Option<&'static str> {
    let v = env::var("IMAGEOPTIMIZER_CPU").ok()?;
    match (v.trim().to_ascii_lowercase().as_str(), is_msvc) {
        ("native" | "avx2" | "x86-64-v3", true) => Some("/arch:AVX2"),
        ("native", false) => Some("-march=native"),
        ("avx2" | "x86-64-v3", false) => Some("-march=x86-64-v3"),
        _ => None,
    }
}

fn find_in_path(cmd: &str) -> Option<PathBuf> {
    let path_var = env::var_os("PATH")?;
    let exts: &[&str] = if cfg!(windows) { &["", ".exe", ".cmd", ".bat"] } else { &[""] };
    for dir in env::split_paths(&path_var) {
        for ext in exts {
            let cand = dir.join(format!("{cmd}{ext}"));
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Locates Perl for libaom RTCD generation, falling back to Git for Windows' bundled perl.exe.
fn find_perl() -> Option<PathBuf> {
    if let Some(p) = find_in_path("perl") {
        return Some(p);
    }
    if cfg!(windows) {
        for cand in [
            r"C:\Program Files\Git\usr\bin\perl.exe",
            r"C:\Program Files (x86)\Git\usr\bin\perl.exe",
        ] {
            let p = PathBuf::from(cand);
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(git) = find_in_path("git") {
            if let Some(root) = git.parent().and_then(Path::parent) {
                let p = root.join("usr").join("bin").join("perl.exe");
                if p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    None
}

struct Built {
    out_dir: PathBuf,
    build_dir: PathBuf,
    libs: Vec<PathBuf>,
}

fn cmake_static(
    name: &str,
    src: &Path,
    is_msvc: bool,
    configure: impl FnOnce(&mut cmake::Config),
) -> Built {
    // Reuse a caller-managed native build cache (e.g., across Rust PGO stages) when configured.
    let root = env::var("IMAGEOPTIMIZER_NATIVE_CACHE_DIR")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env::var("OUT_DIR").unwrap()));
    let dest = root.join(name);
    let _ = fs::create_dir_all(&dest);
    let mut cfg = cmake::Config::new(src);
    cfg.out_dir(&dest).profile("Release")
        .define("BUILD_SHARED_LIBS", "OFF")
        .define("CMAKE_POSITION_INDEPENDENT_CODE", "ON")
        // Build every dependency with the static CRT on MSVC (/MT) so that the final
        // executable does not need the Visual C++ Redistributable.
        .define("CMAKE_POLICY_DEFAULT_CMP0091", "NEW")
        // CMake 4.x removed compatibility with cmake_minimum_required < 3.5 (used by MozJPEG 4.1.5).
        .define("CMAKE_POLICY_VERSION_MINIMUM", "3.5")
        // Avoid C++20 module dependency scanning errors with clang-cl + Ninja on CMake 3.28+.
        .define("CMAKE_CXX_SCAN_FOR_MODULES", "OFF");
    if let Ok(cc) = env::var("CC") {
        let cc = cc.trim();
        if !cc.is_empty() {
            cfg.define("CMAKE_C_COMPILER", cc.replace('\\', "/"));
        }
    }
    if let Ok(cxx) = env::var("CXX") {
        let cxx = cxx.trim();
        if !cxx.is_empty() {
            cfg.define("CMAKE_CXX_COMPILER", cxx.replace('\\', "/"));
        }
    }
    if is_msvc {
        cfg.define("CMAKE_MSVC_RUNTIME_LIBRARY", "MultiThreaded");
        cfg.static_crt(true);
        // cmake-rs overrides CMake's default /EHsc; clang-cl rejects MSVC STL headers without it.
        cfg.cxxflag("/EHsc");
    } else if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        // MinGW GCC on Win64 has 16-byte stack alignment; avoid 32-byte aligned AVX2 spills (GCC PR54412).
        cfg.cflag("-Wa,-muse-unaligned-vector-move")
            .cxxflag("-Wa,-muse-unaligned-vector-move");
    }
    if let Some(flag) = native_cpu_flag(is_msvc) {
        cfg.cflag(flag).cxxflag(flag);
    }
    configure(&mut cfg);
    let out_dir = cfg.build();
    let build_dir = out_dir.join("build");
    let mut libs = Vec::new();
    collect_libs(&out_dir, &mut libs);
    // Prefer installed libraries under `lib/` or `lib64/` over intermediate files in `build/`.
    libs.sort_by_key(|p| {
        let in_build = p.starts_with(&build_dir);
        (in_build, p.clone())
    });
    Built { out_dir, build_dir, libs }
}

fn collect_libs(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            collect_libs(&p, out);
        } else if matches!(p.extension().and_then(|x| x.to_str()), Some("a") | Some("lib")) {
            out.push(p);
        }
    }
}

/// Maps a file name such as `libbrotlienc-static.a` / `brotlienc-static.lib` to `brotlienc`.
fn lib_stem(p: &Path) -> String {
    let stem = p.file_stem().unwrap().to_string_lossy().to_string();
    let stem = stem.strip_prefix("lib").unwrap_or(&stem).to_string();
    stem.strip_suffix("-static").unwrap_or(&stem).to_string()
}

fn link_named(libs: &[PathBuf], wanted: &[&str], is_msvc: bool) {
    for name in wanted {
        // On MSVC mozjpeg's static library is `jpeg-static.lib`; elsewhere `libjpeg.a`.
        let found = libs.iter().find(|p| lib_stem(p) == *name);
        match found {
            Some(p) => {
                println!("cargo:rustc-link-search=native={}", p.parent().unwrap().display());
                let file = p.file_stem().unwrap().to_string_lossy().to_string();
                let linkname = if is_msvc || !file.starts_with("lib") {
                    file.clone()
                } else {
                    file.trim_start_matches("lib").to_string()
                };
                println!("cargo:rustc-link-lib=static={linkname}");
            }
            None => {
                // skcms may be merged into jxl_cms depending on the libjxl version.
                if *name != "skcms" {
                    let available: Vec<String> = libs.iter().map(|p| p.display().to_string()).collect();
                    panic!(
                        "static library '{name}' was not produced by the native build (found: {:?})",
                        available
                    );
                }
            }
        }
    }
}
