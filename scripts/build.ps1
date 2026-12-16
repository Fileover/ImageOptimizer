#Requires -Version 7.0
<#
.SYNOPSIS
  Builds ImageOptimizer.exe (x86_64-pc-windows-msvc, release, static CRT) and stages it in dist/.
.PARAMETER SkipTests
  Do not run the automated tests before building.
.PARAMETER NativeCpu
  Alias for -CpuProfile native (kept for backward compatibility).
.PARAMETER CpuProfile
  Target CPU profile: portable (default x86-64), avx2 (x86-64-v3: AVX2/FMA/BMI2), or native (host CPU).
.PARAMETER ClangCl
  Compile native C/C++ codecs with clang-cl (LLVM) instead of MSVC cl.exe while keeping static /MT CRT.
.PARAMETER Pgo
  Run a 2-stage Rust LLVM Profile-Guided Optimization build (requires rustup llvm-tools component).
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [switch]$NativeCpu,
    [ValidateSet('portable', 'avx2', 'native')]
    [string]$CpuProfile = 'portable',
    [switch]$ClangCl,
    [switch]$Pgo
)

. (Join-Path $PSScriptRoot 'common.ps1')

Assert-Command cargo 'Run scripts/bootstrap.ps1.'
Test-NativeSources
Enter-MsvcEnvironment

if ($NativeCpu) {
    $CpuProfile = 'native'
}

if (Get-Command ninja -ErrorAction SilentlyContinue) {
    $env:CMAKE_GENERATOR = 'Ninja'
}

function Find-ClangCl {
    # Prefer Visual Studio's bundled clang-cl so its version matches the MSVC STL headers (STL1000).
    $vs = Find-VisualStudio
    if ($vs) {
        $vsClang = Join-Path $vs 'VC\Tools\Llvm\x64\bin\clang-cl.exe'
        if (Test-Path $vsClang) { return $vsClang }
    }
    $cmd = Get-Command clang-cl.exe -ErrorAction SilentlyContinue
    if ($cmd) { return $cmd.Source }
    $fallback = 'C:\Program Files\LLVM\bin\clang-cl.exe'
    if (Test-Path $fallback) { return $fallback }
    return $null
}

function Find-LlvmProfdata {
    $sysroot = (& rustc --print sysroot).Trim()
    if ($LASTEXITCODE -ne 0 -or -not $sysroot) { throw 'Failed to query rustc sysroot.' }
    $hit = Get-ChildItem -Path $sysroot -Filter 'llvm-profdata.exe' -Recurse -ErrorAction SilentlyContinue | Select-Object -First 1
    if ($hit) { return $hit.FullName }
    return $null
}

# Pure-PowerShell 24-bit BMP writer for PGO training (zero external dependencies).
function Write-PgoBmp([string]$Path, [int]$Width, [int]$Height, [ValidateSet('photo', 'ui')][string]$Kind) {
    $rowStride = [int]([math]::Ceiling(($Width * 3) / 4) * 4)
    $pixelSize = $rowStride * $Height
    $fileSize = 54 + $pixelSize
    $buf = [byte[]]::new($fileSize)
    $ms = [IO.MemoryStream]::new($buf)
    $bw = [IO.BinaryWriter]::new($ms)
    try {
        $bw.Write([byte[]]@(0x42, 0x4D))
        $bw.Write([uint32]$fileSize)
        $bw.Write([uint16]0)
        $bw.Write([uint16]0)
        $bw.Write([uint32]54)
        $bw.Write([uint32]40)
        $bw.Write([int32]$Width)
        $bw.Write([int32]$Height)
        $bw.Write([uint16]1)
        $bw.Write([uint16]24)
        $bw.Write([uint32]0)
        $bw.Write([uint32]$pixelSize)
        $bw.Write([int32]2835)
        $bw.Write([int32]2835)
        $bw.Write([uint32]0)
        $bw.Write([uint32]0)
    } finally { $bw.Dispose(); $ms.Dispose() }

    $offset = 54
    for ($y = 0; $y -lt $Height; $y++) {
        $rowStart = $offset + ($y * $rowStride)
        for ($x = 0; $x -lt $Width; $x++) {
            if ($Kind -eq 'photo') {
                $h = (($x * 73856093) -bxor ($y * 19349663)) -band 0x1F
                $r = [math]::Min(255, [math]::Max(0, [int](($x * 200 / $Width) + 25 + ($h - 16))))
                $g = [math]::Min(255, [math]::Max(0, [int](($y * 180 / $Height) + 40 + (($x + $y) % 29) - 14)))
                $b = [math]::Min(255, [math]::Max(0, [int](220 - ($y * 140 / $Height) + (($x * 3 - $y) % 23) - 11)))
            } else {
                $r = 28; $g = 32; $b = 42
                if (($x % 32) -eq 0 -or ($y % 32) -eq 0) { $r = 48; $g = 56; $b = 70 }
                if ($y -lt 36) { $r = 35; $g = 65; $b = 135 }
                elseif (($x % 96) -ge 10 -and ($x % 96) -lt 86 -and ($y % 72) -ge 8 -and ($y % 72) -lt 64) {
                    if (($y % 10) -lt 4 -and ($x % 13) -lt 9) { $r = 210; $g = 215; $b = 225 }
                    else { $r = 38; $g = 44; $b = 58 }
                }
            }
            $idx = $rowStart + ($x * 3)
            $buf[$idx]     = [byte]$b
            $buf[$idx + 1] = [byte]$g
            $buf[$idx + 2] = [byte]$r
        }
    }
    [IO.File]::WriteAllBytes($Path, $buf)
}

function Invoke-PgoTraining([string]$ExePath, [string]$ProfDir) {
    $work = Join-Path ([IO.Path]::GetTempPath()) ("imgopt-pgo-" + [guid]::NewGuid().ToString('N'))
    $inDir = Join-Path $work 'in'
    $outDir = Join-Path $work 'out'
    New-Item -ItemType Directory -Force -Path $inDir, $outDir | Out-Null
    $prevProfileFile = $env:LLVM_PROFILE_FILE
    $env:LLVM_PROFILE_FILE = Join-Path $ProfDir 'pgo-%p-%m.profraw'
    try {
        $photoBmp = Join-Path $work 'photo.bmp'
        $uiBmp    = Join-Path $work 'ui.bmp'
        Write-PgoBmp $photoBmp 192 144 'photo'
        Write-PgoBmp $uiBmp    240 180 'ui'

        $photoPng = Join-Path $inDir 'photo.png'
        $uiPng    = Join-Path $inDir 'ui.png'
        $photoJpg = Join-Path $inDir 'photo.jpg'
        $uiAvif   = Join-Path $inDir 'ui.avif'
        $photoWbp = Join-Path $inDir 'photo.webp'

        Invoke-Native $ExePath @('--quiet', '--opt', '2', $photoBmp, $photoPng)
        Invoke-Native $ExePath @('--quiet', '--opt', '2', $uiBmp, $uiPng)
        Invoke-Native $ExePath @('--quiet', '-q', '90', $photoBmp, $photoJpg)
        Invoke-Native $ExePath @('--quiet', '--lossless', '--speed', '8', '--keep-larger', $uiPng, $uiAvif)
        Invoke-Native $ExePath @('--quiet', '--lossless', '--keep-larger', $photoPng, $photoWbp)

        # Exercise hot Rust paths: OxiPNG + Zopfli (--max-compression), lossless verify, decoders, scheduler.
        Invoke-Native $ExePath @('--quiet', '--lossless', '--max-compression', '--keep-larger', $photoPng, (Join-Path $outDir 'photo_opt.png'))
        Invoke-Native $ExePath @('--quiet', '--lossless', '--max-compression', '--keep-larger', $uiPng, (Join-Path $outDir 'ui_opt.png'))
        Invoke-Native $ExePath @('--quiet', '--lossless', '--max-compression', '--keep-larger', $uiAvif, (Join-Path $outDir 'avif_to_png.png'))
        Invoke-Native $ExePath @('--quiet', '--lossless', '--opt', '4', '--keep-larger', $photoWbp, (Join-Path $outDir 'webp_to_png.png'))
        Invoke-Native $ExePath @('--quiet', '--lossless', '--effort', '9', '--keep-larger', $photoPng, (Join-Path $outDir 'photo.jxl'))
        Invoke-Native $ExePath @('--quiet', '--lossless', '--effort', '9', '--keep-larger', $uiAvif, (Join-Path $outDir 'avif_to_jxl.jxl'))
        Invoke-Native $ExePath @('--quiet', '--lossless', '--max-compression', '--allow_expert_options', '--keep-larger', $photoJpg, (Join-Path $outDir 'jpg_to_jxl.jxl'))
        Invoke-Native $ExePath @('--quiet', '--keep-larger', $photoJpg, (Join-Path $outDir 'jpg_opt.jpg'))
        Invoke-Native $ExePath @('--quiet', '--input', $inDir, '--output', (Join-Path $outDir 'batch'), '--format', 'png', '--lossless', '--opt', '3', '--jobs', '2', '--threads', '2', '--report')
    } finally {
        $env:LLVM_PROFILE_FILE = $prevProfileFile
        Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
    }
}

$ccTag = 'msvc'
if ($ClangCl) {
    $clangPath = Find-ClangCl
    if (-not $clangPath) { throw 'clang-cl.exe was not found. Install LLVM or the Visual Studio Clang component.' }
    $clangDir = Split-Path -Parent $clangPath
    # Always prepend so VS's matched clang-cl takes precedence over any older LLVM earlier in PATH.
    $env:PATH = "$clangDir;$env:PATH"
    $env:CC = $clangPath
    $env:CXX = $clangPath
    $ccTag = 'clangcl'
    Write-Step "Using clang-cl for native C/C++ codecs ($clangPath)"
    & $clangPath --version | Select-Object -First 1 | ForEach-Object { Write-Host "    $_" }
}

$baseRustFlags = '-C target-feature=+crt-static'
switch ($CpuProfile) {
    'avx2' {
        Write-Step 'Enabling AVX2 / x86-64-v3 CPU tuning (target-cpu=x86-64-v3 + /arch:AVX2)'
        $env:IMAGEOPTIMIZER_CPU = 'avx2'
        $baseRustFlags = '-C target-feature=+crt-static -C target-cpu=x86-64-v3'
    }
    'native' {
        Write-Step 'Enabling host CPU tuning (target-cpu=native + /arch:AVX2)'
        $env:IMAGEOPTIMIZER_CPU = 'native'
        $baseRustFlags = '-C target-feature=+crt-static -C target-cpu=native'
    }
    default {
        $env:IMAGEOPTIMIZER_CPU = ''
    }
}

if ($Pgo) {
    $profdata = Find-LlvmProfdata
    if (-not $profdata) {
        Write-Step 'Installing rustup llvm-tools component for PGO'
        Invoke-Native rustup @('component', 'add', 'llvm-tools')
        $profdata = Find-LlvmProfdata
        if (-not $profdata) { throw 'llvm-profdata.exe was not found even after installing llvm-tools.' }
    }

    # Share native C/C++ libraries across PGO Stage 1 and Stage 2 (identical compiler & CPU flags).
    $depsHash = (Get-FileHash -Algorithm SHA256 (Join-Path $Root 'native/dependencies.json')).Hash.Substring(0, 12).ToLowerInvariant()
    $nativeCache = Join-Path $Root "target/native-cache-$ccTag-$CpuProfile-$depsHash"
    New-Item -ItemType Directory -Force -Path $nativeCache | Out-Null
    $env:IMAGEOPTIMIZER_NATIVE_CACHE_DIR = $nativeCache

    $pgoDir = Join-Path $Root "target/pgo-data-$ccTag-$CpuProfile"
    if (Test-Path $pgoDir) { Remove-Item -Recurse -Force $pgoDir }
    New-Item -ItemType Directory -Force -Path $pgoDir | Out-Null
    $pgoDirPosix = $pgoDir.Replace('\', '/')

    Write-Step 'PGO Stage 1/3: building instrumented ImageOptimizer.exe'
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "$baseRustFlags -C profile-generate=$pgoDirPosix"
    Invoke-Native cargo @('build', '--release', '--locked', '--target', $Target, '--bin', 'ImageOptimizer')

    $stage1Exe = Join-Path $Root "target/$Target/release/ImageOptimizer.exe"
    Write-Step 'PGO Stage 2/3: running representative lossless training workload'
    Invoke-PgoTraining $stage1Exe $pgoDir

    $rawProfiles = @(Get-ChildItem -Path $pgoDir -Filter '*.profraw')
    if ($rawProfiles.Count -eq 0) { throw "PGO training produced no .profraw files in $pgoDir" }
    $mergedProf = Join-Path $pgoDir 'merged.profdata'
    Invoke-Native $profdata (@('merge', '-o', $mergedProf) + ($rawProfiles | ForEach-Object { $_.FullName }))
    Write-Ok ("Merged $($rawProfiles.Count) PGO profile file(s) -> $([math]::Round((Get-Item $mergedProf).Length / 1KB, 1)) KiB")

    $mergedProfPosix = $mergedProf.Replace('\', '/')
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = "$baseRustFlags -C profile-use=$mergedProfPosix -C llvm-args=-pgo-warn-missing-function"
    Write-Step 'PGO Stage 3/3: rebuilding ImageOptimizer.exe with profile-guided optimizations'
} else {
    $env:CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS = $baseRustFlags
}

if (-not $SkipTests) {
    Write-Step 'Running automated tests (cargo test --locked)'
    Invoke-Native cargo @('test', '--locked', '--release', '--target', $Target)
}

Write-Step 'Building ImageOptimizer.exe'
Invoke-Native cargo @('build', '--release', '--locked', '--target', $Target, '--bin', 'ImageOptimizer')

$exe  = Join-Path $Root "target/$Target/release/ImageOptimizer.exe"
if (-not (Test-Path $exe)) { throw "Build finished but $exe does not exist." }
$dist = Join-Path $Root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item $exe $dist -Force
Copy-Item (Join-Path $Root 'LICENSE') (Join-Path $dist 'LICENSE') -Force
Copy-Item (Join-Path $Root 'licenses/THIRD-PARTY-NOTICES.md') (Join-Path $dist 'THIRD-PARTY-NOTICES.md') -Force

$hash = (Get-FileHash -Algorithm SHA256 (Join-Path $dist 'ImageOptimizer.exe')).Hash
Set-Content -LiteralPath (Join-Path $dist 'ImageOptimizer.exe.sha256') -Value "$hash  ImageOptimizer.exe"
Write-Ok "dist/ImageOptimizer.exe  ($([math]::Round((Get-Item $exe).Length/1MB,2)) MiB)  SHA256 $hash"
Write-Step 'Next: scripts/verify-build.ps1 (static linking and dependency check)'
