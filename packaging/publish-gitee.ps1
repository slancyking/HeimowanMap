param(
    [Parameter(Mandatory = $true)][string]$Owner,
    [Parameter(Mandatory = $true)][string]$Repository,
    [Parameter(Mandatory = $true)][string]$Token,
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$DistDir = "dist"
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($Owner) -or
    [string]::IsNullOrWhiteSpace($Repository) -or
    [string]::IsNullOrWhiteSpace($Token)) {
    throw "GITEE_OWNER, GITEE_REPO and GITEE_ACCESS_TOKEN are required."
}
if ($Tag -notmatch '^v[0-9]+\.[0-9]+\.[0-9]+$') {
    throw "Unsupported release tag: $Tag"
}

$version = $Tag.TrimStart('v')
$assetName = "heimowan-map-$version-win-x64.zip"
$assetPath = Join-Path $DistDir $assetName
$checksumName = "$assetName.sha256"
$checksumPath = Join-Path $DistDir $checksumName
$giteeDist = Join-Path $DistDir "gitee"
$manifestPath = Join-Path $giteeDist "latest.json"

foreach ($path in @($assetPath, $checksumPath)) {
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Missing release artifact: $path"
    }
}
New-Item -ItemType Directory -Path $giteeDist -Force | Out-Null

$apiBase = "https://gitee.com/api/v5/repos/$Owner/$Repository"
$headers = @{
    Authorization = "Bearer $Token"
    Accept = "application/json"
    "User-Agent" = "HeimowanMap-GitHub-Actions"
}

function Get-GiteeErrorMessage($ErrorRecord) {
    $status = $ErrorRecord.Exception.Response.StatusCode.value__
    $detail = $ErrorRecord.ErrorDetails.Message
    if ([string]::IsNullOrWhiteSpace($detail)) {
        $detail = $ErrorRecord.Exception.Message
    }
    return "HTTP $status : $detail"
}

$release = $null
try {
    $release = Invoke-RestMethod -Method Get -Uri "$apiBase/releases/tags/$Tag" -Headers $headers -TimeoutSec 30
} catch {
    $status = $_.Exception.Response.StatusCode.value__
    if ($status -ne 404) {
        throw "Unable to query Gitee release ${Tag}: $(Get-GiteeErrorMessage $_)"
    }
}

if ($null -eq $release) {
    $notes = "自动发布 $Tag。完整更新记录见仓库 CHANGELOG.md。"
    $releaseFields = @{
        tag_name = $Tag
        name = $Tag
        body = $notes
        prerelease = "false"
        target_commitish = "main"
    }
    try {
        $release = Invoke-RestMethod `
            -Method Post `
            -Uri "$apiBase/releases" `
            -Headers $headers `
            -ContentType "application/x-www-form-urlencoded" `
            -Body $releaseFields `
            -TimeoutSec 60
    } catch {
        throw "Unable to create Gitee release ${Tag}: $(Get-GiteeErrorMessage $_)"
    }
}

$releaseId = [long]$release.id
if ($releaseId -le 0) {
    throw "Gitee did not return a numeric release id for $Tag."
}

$downloadUrl = "https://gitee.com/$Owner/$Repository/releases/download/$Tag/$assetName"
$size = (Get-Item -LiteralPath $assetPath).Length
$hash = (Get-FileHash -LiteralPath $assetPath -Algorithm SHA256).Hash.ToLowerInvariant()
$manifest = [ordered]@{
    version = $version
    tag = $Tag
    published_at = (Get-Date).ToUniversalTime().ToString("o")
    notes = "See the Gitee Release page for changes."
    asset = [ordered]@{
        name = $assetName
        url = $downloadUrl
        sha256 = $hash
        size = $size
    }
}
$manifest | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $manifestPath -Encoding utf8NoBOM

$attachmentsUrl = "$apiBase/releases/$releaseId/attach_files"
$existing = Invoke-RestMethod -Method Get -Uri "${attachmentsUrl}?per_page=100" -Headers $headers -TimeoutSec 30
if ($existing -is [array]) {
    $existingItems = $existing
} elseif ($null -ne $existing.assets) {
    $existingItems = @($existing.assets)
} else {
    $existingItems = @($existing)
}

foreach ($artifact in @($assetPath, $checksumPath, $manifestPath)) {
    $fileName = Split-Path -Leaf $artifact
    if (@($existingItems | Where-Object { $_.name -eq $fileName }).Count -gt 0) {
        Write-Output "Gitee attachment already exists, skipping: $fileName"
        continue
    }
    try {
        $uploaded = Invoke-RestMethod `
            -Method Post `
            -Uri $attachmentsUrl `
            -Headers $headers `
            -Form @{ file = Get-Item -LiteralPath $artifact } `
            -TimeoutSec 300
    } catch {
        throw "Unable to upload $fileName to Gitee: $(Get-GiteeErrorMessage $_)"
    }
    if ($uploaded.name -ne $fileName) {
        throw "Gitee returned an unexpected attachment name for $fileName."
    }
    Write-Output "Uploaded Gitee attachment: $fileName"
}

$finalAttachments = @(Invoke-RestMethod -Method Get -Uri "${attachmentsUrl}?per_page=100" -Headers $headers -TimeoutSec 30)
foreach ($required in @($assetName, $checksumName, "latest.json")) {
    if (@($finalAttachments | Where-Object { $_.name -eq $required }).Count -eq 0) {
        throw "Gitee release is missing attachment: $required"
    }
}

Write-Output "Gitee release ready: https://gitee.com/$Owner/$Repository/releases/tag/$Tag"
Write-Output "Gitee release attachment size: $size"
Write-Output "Gitee release attachment SHA-256: $hash"
