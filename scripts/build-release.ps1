# Builds the sub-100KB WallSlides Windows x86_64 MSVC release binary using Rust Nightly + build-std.
# Keeps nightly -Z flags strictly outside .cargo/config.toml so stable `cargo check`/`cargo test` stay clean.
param(
    [string]$Toolchain = "nightly-x86_64-pc-windows-msvc",
    [switch]$EmitMap
)

$ErrorActionPreference = "Stop"
$RepoRoot = Split-Path -Parent $PSScriptRoot
$Target = "x86_64-pc-windows-msvc"
$MaxBytes = 102400

Push-Location $RepoRoot
try {
    $flags = @(
        "-C target-feature=-crt-static",
        "-C link-arg=/OPT:REF",
        "-C link-arg=/OPT:ICF",
        "-C link-arg=/INCREMENTAL:NO",
        "-C link-arg=/DEBUG:NONE",
        "-Z unstable-options",
        "-C panic=immediate-abort"
    )
    if ($EmitMap) {
        $flags += "-C link-arg=/MAP:target/wallslides.map"
    }
    $env:RUSTFLAGS = $flags -join " "

    cargo "+$Toolchain" build --release `
        -Z build-std=std,panic_abort `
        -Z build-std-features=optimize_for_size `
        --target $Target

    if ($LASTEXITCODE -ne 0) {
        exit $LASTEXITCODE
    }

    $exe = Get-Item "target\$Target\release\wallslides.exe"
    $kb = [math]::Round($exe.Length / 1024, 2)
    Write-Output "Built $($exe.FullName): $($exe.Length) bytes ($kb KB)"

    if ($exe.Length -ge $MaxBytes) {
        Write-Error "Binary size ($($exe.Length) bytes) exceeded the 100 KB ($MaxBytes bytes) budget!"
        exit 1
    }
} finally {
    Pop-Location
}
