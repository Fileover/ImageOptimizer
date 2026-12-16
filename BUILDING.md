# Building

## GitHub Actions CI (recommended)

The repository includes [`.github/workflows/ci.yml`](.github/workflows/ci.yml), which builds and verifies the project
automatically on every push, pull request, manual trigger (`workflow_dispatch`), and version tag (`v*`):

* **`windows-x64` (`windows-latest`, Standard `x86-64`):** installs NASM and Ninja, fetches/caches the pinned
  upstream sources via `scripts/bootstrap.ps1`, installs `llvm-tools`, builds with
  `scripts/build.ps1 -CpuProfile portable -ClangCl -Pgo` (static `/MT` + `+crt-static` + 2-stage Rust LLVM PGO),
  verifies PE x64 and `dumpbin /dependents` via `scripts/verify-build.ps1`, and uploads `ImageOptimizer-windows-x64`.
* **`windows-x64-avx2` (`windows-latest`, AVX2 `x86-64-v3`):** sets up MSYS2 UCRT64 (`gcc`, `cmake`, `ninja`, `nasm`),
  adds the `x86_64-pc-windows-gnu` Rust target, builds a 100% static MinGW-w64 executable via
  `scripts/build-mingw.ps1 -CpuProfile avx2` (static `libstdc++`, `libgcc`, `libwinpthread`, and all codecs; only
  Windows system and built-in UCRT DLLs), verifies via `scripts/verify-build.ps1 -AllowWindowsCrt`, and uploads
  `ImageOptimizer-windows-x64-avx2`.
* **`linux-x64` (`ubuntu-latest`):** builds native dependencies and runs `cargo test --locked`.
* **`release` (on `v*` tags):** packages both `windows-x64` (standard) and `windows-x64-avx2` (AVX2) archives,
  standalone `.exe` + `.sha256` assets, and publishes a GitHub Release with build-selection notes and SHA-256 table.

## Local Windows x64 build

Requirements: Windows 10/11 x64, PowerShell 7, Git, CMake ≥ 3.16, Visual Studio 2022 Build Tools (MSVC v143 +
Windows SDK), rustup, optionally NASM (MozJPEG SIMD) and Ninja.

```powershell
pwsh scripts/bootstrap.ps1 -InstallTools   # tools via winget, Rust toolchain + target, pinned native sources
pwsh scripts/build.ps1                     # tests + release build -> dist/ImageOptimizer.exe (+ sha256, licenses)
pwsh scripts/verify-build.ps1              # PE x64, dumpbin /dependents, smoke test
```

* `bootstrap.ps1` is the only step needing network; it clones the tags/commits of `native/dependencies.json`
  (libjxl with its brotli/highway/skcms submodules) and refuses mismatching commits.
* `build-native.ps1` builds only the static C/C++ libraries (cached by Cargo); `build.ps1` runs everything.
* The build is offline and reproducible: `rust-toolchain.toml` pins Rust 1.97.0, `Cargo.lock` pins crates (`--locked`).
* Static CRT: libraries use `CMAKE_MSVC_RUNTIME_LIBRARY=MultiThreaded` (`/MT`), MozJPEG uses `WITH_CRT_DLL=OFF`, and
  Rust uses `-C target-feature=+crt-static` (`.cargo/config.toml`).
* CPU tuning, Clang-CL, PGO, and MinGW-w64 static builds (optional):
  * MSVC / Clang-CL (`scripts/build.ps1`): pass `-CpuProfile portable|avx2|native` (alias `-NativeCpu`), `-ClangCl`
    (build native C/C++ codecs with Visual Studio's bundled `clang-cl` while keeping static `/MT` CRT), and `-Pgo`
    (2-stage Rust LLVM PGO via `llvm-profdata`).
  * MinGW-w64 UCRT GCC (`scripts/build-mingw.ps1`): pass `-CpuProfile avx2|portable|native` to build a standalone
    static `x86_64-pc-windows-gnu` executable (static `libstdc++`, `libgcc`, `libwinpthread`, and codecs) with GCC
    `-O3` optimization across `libjxl`, `brotli`, `aom`, and `libdeflate`.
* `update-dependencies.ps1` reports newer upstream tags (`-Apply` edits `dependencies.json`; then re-run bootstrap and
  all tests).

## Linux (development / CI tests)

`cargo test --locked` works with GCC/CMake/Ninja/NASM after cloning the pinned sources into `native/` as listed in
`native/dependencies.json`.

## Troubleshooting

* `static library 'xxx' was not produced by the native build` — `build.rs` locates the CMake outputs by file stem
  (`jpeg-static.lib`, `libwebp.lib`, `jxl.lib`, `brotlienc.lib`, …). If a newer upstream renames one, adjust
  `link_named` in `build.rs`.
* `missing upstream sources` — run `scripts/bootstrap.ps1`.
* Slow JPEG coding — NASM was not found (MozJPEG built without SIMD; output identical).
