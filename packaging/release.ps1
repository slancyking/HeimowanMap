param(
    [string]$Version = "0.2.23"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    cargo fmt --all -- --check
    cargo clippy --workspace --all-targets -- -D warnings
    cargo test --workspace --offline
    cargo build --release --target x86_64-pc-windows-msvc --offline
    cargo run --release --package embed-icon --offline -- target\x86_64-pc-windows-msvc\release\cg-app.exe assets\app-icon.png

    $stage = Join-Path $root "dist\staging"
    $dist = Join-Path $root "dist"
    $rootFull = [System.IO.Path]::GetFullPath($root).TrimEnd('\') + '\'
    $stageFull = [System.IO.Path]::GetFullPath($stage)
    if (-not $stageFull.StartsWith($rootFull, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to clean a staging path outside the repository."
    }
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    Copy-Item -LiteralPath (Join-Path $root "target\x86_64-pc-windows-msvc\release\cg-app.exe") (Join-Path $stage "heimowan-map.exe")
    Copy-Item -LiteralPath (Join-Path $root "README.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "USER_GUIDE.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "CHANGELOG.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "PRIVACY.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "LICENSE") $stage
    Copy-Item -LiteralPath (Join-Path $root "NOTICE.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "packaging\README.txt") $stage

    $zip = Join-Path $dist "heimowan-map-$Version-win-x64.zip"
    if (Test-Path -LiteralPath $zip) {
        Remove-Item -LiteralPath $zip -Force
    }
    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -CompressionLevel Optimal
    $hash = Get-FileHash -LiteralPath $zip -Algorithm SHA256
    "$($hash.Hash.ToLowerInvariant())  $(Split-Path -Leaf $zip)" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
    Write-Output "Release: $zip"
    Write-Output "SHA-256: $($hash.Hash.ToLowerInvariant())"
}
finally {
    Pop-Location
}
