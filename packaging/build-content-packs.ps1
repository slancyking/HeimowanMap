param(
    [Parameter(Mandatory = $true)][ValidateRange(1, [uint64]::MaxValue)][uint64]$Revision,
    [string]$DistDir = "dist"
)

$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$data = Join-Path $root "crates\cg-guide\data"
$dist = Join-Path $root $DistDir
$stageRoot = Join-Path $dist "content-staging"
New-Item -ItemType Directory -Path $dist -Force | Out-Null

function Read-Pack([string]$Name) {
    return Get-Content -LiteralPath (Join-Path $data $Name) -Raw -Encoding utf8 | ConvertFrom-Json
}

function Write-Zip([string]$Profile, [string]$JsonPath) {
    $profileStage = Join-Path $stageRoot $Profile
    New-Item -ItemType Directory -Path $profileStage -Force | Out-Null
    Copy-Item -LiteralPath $JsonPath -Destination (Join-Path $profileStage "gathering.json")
    $assetName = "heimowan-content-$Profile-gathering-r$Revision.zip"
    $zip = Join-Path $dist $assetName
    if (Test-Path -LiteralPath $zip) { Remove-Item -LiteralPath $zip -Force }
    Compress-Archive -LiteralPath (Join-Path $profileStage "gathering.json") -DestinationPath $zip -CompressionLevel Optimal
    $hash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash.ToLowerInvariant()
    "$hash  $assetName" | Set-Content -LiteralPath "$zip.sha256" -Encoding ascii
    Write-Output "Content pack: $zip"
}

$sources = [System.Collections.Generic.List[object]]::new()
$items = [System.Collections.Generic.List[object]]::new()
$locations = [System.Collections.Generic.List[object]]::new()
foreach ($file in @("gathering.json", "bluecg_hunting.json", "bluecg_wiki_gathering.json")) {
    $pack = Read-Pack $file
    foreach ($entry in $pack.sources) { $sources.Add($entry) }
    foreach ($entry in $pack.items) { $items.Add($entry) }
    foreach ($entry in $pack.locations) { $locations.Add($entry) }
}
$bluePath = Join-Path $stageRoot "bluecg-gathering.json"
New-Item -ItemType Directory -Path $stageRoot -Force | Out-Null
[ordered]@{
    schema_version = 1
    sources = @($sources.ToArray())
    items = @($items.ToArray())
    locations = @($locations.ToArray())
} | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $bluePath -Encoding utf8NoBOM
Write-Zip -Profile "bluecg" -JsonPath $bluePath

Write-Zip -Profile "mainland-classic-3000" -JsonPath (Join-Path $data "mainland_classic_gathering.json")
Remove-Item -LiteralPath $stageRoot -Recurse -Force
