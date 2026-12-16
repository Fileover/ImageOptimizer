#Requires -Version 7.0
<#
.SYNOPSIS
  Builds a standalone static ImageOptimizer.exe via x86_64-pc-windows-gnu (MinGW-w64 UCRT GCC) and stages it in dist/.
.PARAMETER SkipTests
  Do not run the automated tests before building.
.PARAMETER CpuProfile
  Target CPU profile: portable (x86-64), avx2 (default, x86-64-v3: AVX2/FMA/BMI2), or native (host CPU).
#>
[CmdletBinding()]
param(
    [switch]$SkipTests,
    [ValidateSet('portable', 'avx2', 'native')]
    [string]$CpuProfile = 'avx2'
)

. (Join-Path $PSScriptRoot 'common.ps1')

$GnuTarget = 'x86_64-pc-windows-gnu'

Assert-Command cargo 'Run scripts/bootstrap.ps1.'
Assert-Command gcc 'Install MinGW-w64 UCRT64 GCC and add its bin/ folder to PATH.'
Assert-Command g++ 'Install MinGW-w64 UCRT64 G++ and add its bin/ folder to PATH.'
Assert-Command cmake 'Install CMake and add it to PATH.'
Test-NativeSources

Write-Step 'MinGW-w64 GCC toolchain'
& gcc --version | Select-Object -First 1 | ForEach-Object { Write-Host "    $_" }

if (Get-Command ninja -ErrorAction SilentlyContinue) {
    $env:CMAKE_GENERATOR = 'Ninja'
}

$env:IMAGEOPTIMIZER_STATIC_MINGW = '1'
$env:CC = 'gcc.exe'
$env:CXX = 'g++.exe'
$env:CC_x86_64_pc_windows_gnu = 'gcc.exe'
$env:CXX_x86_64_pc_windows_gnu = 'g++.exe'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = 'gcc.exe'

# Use MinGW's own UCRT objects/libs instead of rustc's bundled msvcrt self-contained stubs.
$rustFlags = '-C link-self-contained=no'
switch ($CpuProfile) {
    'avx2' {
        Write-Step 'Enabling AVX2 / x86-64-v3 CPU tuning (target-cpu=x86-64-v3 + -march=x86-64-v3)'
        $env:IMAGEOPTIMIZER_CPU = 'avx2'
        $rustFlags = "$rustFlags -C target-cpu=x86-64-v3"
    }
    'native' {
        Write-Step 'Enabling host CPU tuning (target-cpu=native + -march=native)'
        $env:IMAGEOPTIMIZER_CPU = 'native'
        $rustFlags = "$rustFlags -C target-cpu=native"
    }
    default {
        $env:IMAGEOPTIMIZER_CPU = ''
    }
}
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_RUSTFLAGS = $rustFlags

if (-not $SkipTests) {
    Write-Step "Running automated tests (cargo test --locked --release --target $GnuTarget)"
    Invoke-Native cargo @('test', '--locked', '--release', '--target', $GnuTarget)
}

Write-Step "Building ImageOptimizer.exe ($GnuTarget, static MinGW)"
Invoke-Native cargo @('build', '--release', '--locked', '--target', $GnuTarget, '--bin', 'ImageOptimizer')

$exe = Join-Path $Root "target/$GnuTarget/release/ImageOptimizer.exe"
if (-not (Test-Path $exe)) { throw "Build finished but $exe does not exist." }
$dist = Join-Path $Root 'dist'
New-Item -ItemType Directory -Force -Path $dist | Out-Null
Copy-Item $exe $dist -Force
Copy-Item (Join-Path $Root 'LICENSE') (Join-Path $dist 'LICENSE') -Force
Copy-Item (Join-Path $Root 'licenses/THIRD-PARTY-NOTICES.md') (Join-Path $dist 'THIRD-PARTY-NOTICES.md') -Force

$hash = (Get-FileHash -Algorithm SHA256 (Join-Path $dist 'ImageOptimizer.exe')).Hash
Set-Content -LiteralPath (Join-Path $dist 'ImageOptimizer.exe.sha256') -Value "$hash  ImageOptimizer.exe"
Write-Ok "dist/ImageOptimizer.exe  ($([math]::Round((Get-Item $exe).Length/1MB,2)) MiB)  SHA256 $hash"
Write-Step 'Next: scripts/verify-build.ps1 -AllowWindowsCrt'
