param(
    [string]$Version,
    [ValidateSet("bluecg")]
    [string]$ClientProfile = "bluecg",
    [switch]$SkipChecks
)

$ErrorActionPreference = "Stop"
if ([string]::IsNullOrWhiteSpace($env:SERVER_ADDR)) {
    throw "SERVER_ADDR is required to package the client."
}
$serverAddress = $null
if (-not [System.Net.IPAddress]::TryParse($env:SERVER_ADDR.Trim(), [ref]$serverAddress) -or
    $serverAddress.AddressFamily -ne [System.Net.Sockets.AddressFamily]::InterNetwork -or
    $serverAddress.ToString() -ne $env:SERVER_ADDR.Trim()) {
    throw "SERVER_ADDR must be an IPv4 address without a scheme, port or path."
}
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    if ([string]::IsNullOrWhiteSpace($env:HEIMOWAN_MAZE_CREDENTIAL)) {
        throw "A signed HEIMOWAN_MAZE_CREDENTIAL is required to package the client."
    }
    $metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) { throw "Cannot read workspace version." }
    $appVersion = ($metadata.packages | Where-Object { $_.name -eq 'cg-app' }).version
    if (-not $appVersion -or ($Version -and $Version -cne $appVersion)) {
        throw "Package version must match cg-app ($appVersion)."
    }
    $Version = $appVersion
    cargo run --locked --quiet --package cg-maze-auth --bin maze-signer -- check
    if ($LASTEXITCODE -ne 0) { throw "Invalid maze credential for this version." }
    $profiles = (Get-Content -LiteralPath (Join-Path $PSScriptRoot "client-profiles.json") -Raw | ConvertFrom-Json).profiles
    $profile = $profiles.PSObject.Properties[$ClientProfile].Value
    if (-not $profile) { throw "Unknown client profile: $ClientProfile" }
    $feature = [string]$profile.cargo_feature
    $suffix = [string]$profile.artifact_suffix
    if ($feature -cne "client-bluecg" -or $suffix -ne "") {
        throw "The BlueCG package requires the client-bluecg feature and the standard asset name."
    }
    $productName = [string]$profile.product_name
    $executableName = [string]$profile.executable_name
    $outputDirectory = [string]$profile.output_directory
    $targetDirectory = [string]$profile.target_directory
    if ($outputDirectory -notmatch '^[a-z0-9-]+$' -or $targetDirectory -notmatch '^clients/[a-z0-9-]+$') {
        throw "Invalid directory configuration for $ClientProfile"
    }
    if ([string]::IsNullOrWhiteSpace($productName) -or $executableName -notmatch '^[a-z0-9-]+\.exe$') {
        throw "Invalid product or executable configuration for $ClientProfile"
    }
    $dist = Join-Path $root "dist"
    $clientTarget = Join-Path $root ("target\" + ($targetDirectory -replace '/', '\'))
    $builtExe = Join-Path $clientTarget "x86_64-pc-windows-msvc\release\cg-app.exe"

    if (-not $SkipChecks) {
        cargo fmt --all -- --check
        if ($LASTEXITCODE -ne 0) { throw "cargo fmt check failed" }
        cargo clippy --workspace --locked --all-targets -- -D warnings
        if ($LASTEXITCODE -ne 0) { throw "cargo clippy failed" }
        cargo test --workspace --locked --offline
        if ($LASTEXITCODE -ne 0) { throw "cargo test failed" }
    }
    cargo build --release --locked --package cg-app --no-default-features --features $feature --target x86_64-pc-windows-msvc --target-dir $clientTarget --offline
    if ($LASTEXITCODE -ne 0) { throw "Cargo build failed for $ClientProfile" }
    New-Item -ItemType Directory -Path $dist -Force | Out-Null
    $profileCheck = Join-Path $dist "build-profile-check-$ClientProfile.txt"
    Remove-Item -LiteralPath $profileCheck -Force -ErrorAction SilentlyContinue
    Start-Process -FilePath $builtExe -ArgumentList @("--print-build-profile", "`"$profileCheck`"") -Wait -WindowStyle Hidden
    $builtProfile = if (Test-Path -LiteralPath $profileCheck) { (Get-Content -LiteralPath $profileCheck -Raw).Trim() } else { "" }
    if ($builtProfile -ne $ClientProfile) {
        throw "Built profile mismatch: requested=$ClientProfile actual=$builtProfile"
    }
    Remove-Item -LiteralPath $profileCheck -Force -ErrorAction SilentlyContinue
    cargo run --release --locked --package embed-icon --offline -- $builtExe assets\app-icon.png
    if ($LASTEXITCODE -ne 0) { throw "Icon embedding failed for $ClientProfile" }

    $stage = Join-Path $dist $outputDirectory
    $rootFull = [System.IO.Path]::GetFullPath($root).TrimEnd('\') + '\'
    $stageFull = [System.IO.Path]::GetFullPath($stage)
    if (-not $stageFull.StartsWith($rootFull, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Refusing to clean a staging path outside the repository."
    }
    if (Test-Path -LiteralPath $stage) {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
    New-Item -ItemType Directory -Path $stage -Force | Out-Null
    Copy-Item -LiteralPath $builtExe (Join-Path $stage $executableName)
    Copy-Item -LiteralPath (Join-Path $root "README.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "USER_GUIDE.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "CHANGELOG.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "PRIVACY.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "LICENSE") $stage
    Copy-Item -LiteralPath (Join-Path $root "NOTICE.md") $stage
    Copy-Item -LiteralPath (Join-Path $root "PROVENANCE.md") $stage
    $readmeTemplate = Get-Content -LiteralPath (Join-Path $root "packaging\README.txt") -Raw
    $readme = $readmeTemplate.Replace("{{PRODUCT_NAME}}", $productName).Replace("{{EXECUTABLE_NAME}}", $executableName)
    [IO.File]::WriteAllText((Join-Path $stage "README.txt"), $readme, [Text.UTF8Encoding]::new($false))
    @{
        schema_version = 1
        client_profile = $ClientProfile
        display_name = [string]$profile.display_name
        product_name = $productName
        executable_name = $executableName
        cargo_feature = $feature
        version = $Version
        content_revision = $(if ($env:HEIMOWAN_GATHERING_REVISION -match '^\d+$') { [uint64]$env:HEIMOWAN_GATHERING_REVISION } else { 0 })
    } | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $stage "build-profile.json") -Encoding utf8

    $zip = Join-Path $dist "heimowan-map-$Version$suffix-win-x64.zip"
    if (Test-Path -LiteralPath $zip) {
        Remove-Item -LiteralPath $zip -Force
    }
    Compress-Archive -Path (Join-Path $stage "*") -DestinationPath $zip -CompressionLevel Optimal
    $hash = Get-FileHash -LiteralPath $zip -Algorithm SHA256
    "$($hash.Hash.ToLowerInvariant())  $(Split-Path -Leaf $zip)" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
    Write-Output "Release: $zip"
    Write-Output "Output folder: $stage"
    Write-Output "Build target: $clientTarget"
    Write-Output "Client profile: $ClientProfile ($feature)"
    Write-Output "SHA-256: $($hash.Hash.ToLowerInvariant())"
}
finally {
    Pop-Location
}
