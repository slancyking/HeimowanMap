param(
    [Parameter(Mandatory = $true)][string]$Owner,
    [Parameter(Mandatory = $true)][string]$Repository,
    [Parameter(Mandatory = $true)][string]$Token,
    [Parameter(Mandatory = $true)][string]$Tag,
    [string]$DistDir = "dist",
    [ValidateRange(1, 100)][int]$KeepReleases = 5,
    [ValidateRange(1, 10)][int]$MaxUploadAttempts = 6,
    [ValidateRange(1, 10)][int]$MaxAttachmentListAttempts = 4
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

function Get-GiteeErrorStatus($ErrorRecord) {
    try {
        return [int]$ErrorRecord.Exception.Response.StatusCode
    } catch {
        return 0
    }
}

function Test-GiteeTransientFailure([int]$Status) {
    return ($Status -eq 0 -or (@(408, 425, 429, 500, 502, 503, 504) -contains $Status))
}

function Get-GiteeAttachments([string]$AttachmentsUrl) {
    for ($attempt = 1; $attempt -le $MaxAttachmentListAttempts; $attempt++) {
        try {
            $response = Invoke-RestMethod `
                -Method Get `
                -Uri "${AttachmentsUrl}?per_page=100" `
                -Headers $headers `
                -TimeoutSec 30
            if ($response -is [array]) {
                return @($response)
            } elseif ($null -ne $response -and $null -ne $response.assets) {
                return @($response.assets)
            } elseif ($null -eq $response) {
                return @()
            }
            return @($response)
        } catch {
            $status = Get-GiteeErrorStatus $_
            if (-not (Test-GiteeTransientFailure $status) -or $attempt -eq $MaxAttachmentListAttempts) {
                throw "Unable to list Gitee attachments: $(Get-GiteeErrorMessage $_)"
            }
            Write-Output "Gitee attachment list failed transiently (HTTP $status, attempt $attempt/$MaxAttachmentListAttempts); retrying."
            Start-Sleep -Seconds (2 * $attempt)
        }
    }
}

function Get-AllGiteeReleases {
    $all = [System.Collections.Generic.List[object]]::new()
    for ($page = 1; $page -le 100; $page++) {
        $batch = $null
        for ($attempt = 1; $attempt -le 3; $attempt++) {
            try {
                $batch = @(Invoke-RestMethod `
                    -Method Get `
                    -Uri "$apiBase/releases?per_page=100&page=$page" `
                    -Headers $headers `
                    -TimeoutSec 60)
                break
            } catch {
                if ($attempt -eq 3) {
                    throw "Unable to list Gitee releases: $(Get-GiteeErrorMessage $_)"
                }
                Start-Sleep -Seconds (3 * $attempt)
            }
        }
        if ($null -eq $batch -or $batch.Count -eq 0) {
            break
        }
        foreach ($item in $batch) {
            $all.Add($item)
        }
        if ($batch.Count -lt 100) {
            break
        }
    }
    return $all.ToArray()
}

function Remove-GiteeReleaseWithRetry([long]$Id, [string]$TagName) {
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        try {
            Invoke-RestMethod `
                -Method Delete `
                -Uri "$apiBase/releases/$Id" `
                -Headers $headers `
                -TimeoutSec 60 | Out-Null
            return
        } catch {
            if ((Get-GiteeErrorStatus $_) -eq 404) {
                Write-Output "Gitee release already absent: $TagName"
                return
            }
            if ($attempt -eq 3) {
                throw "Unable to delete old Gitee release ${TagName}: $(Get-GiteeErrorMessage $_)"
            }
            Start-Sleep -Seconds (3 * $attempt)
        }
    }
}

function Get-ManagedReleaseVersion([string]$TagName) {
    if ($TagName -notmatch '^v(\d+)\.(\d+)\.(\d+)$') {
        return $null
    }
    return [version]::new([int]$Matches[1], [int]$Matches[2], [int]$Matches[3])
}

function Get-GiteeRetentionPlan([object[]]$Releases, [string]$CurrentTag, [int]$Keep) {
    $managed = @(
        foreach ($item in $Releases) {
            if ($null -eq $item -or [string]::IsNullOrWhiteSpace([string]$item.tag_name)) {
                continue
            }
            $tagName = [string]$item.tag_name
            $version = Get-ManagedReleaseVersion $tagName
            if ($null -ne $version -and [long]$item.id -gt 0) {
                [pscustomobject]@{
                    Tag = $tagName
                    Version = $version
                    Id = [long]$item.id
                }
            }
        }
    )
    $sorted = @(
        $managed | Sort-Object `
            @{ Expression = { $_.Version }; Descending = $true },
            @{ Expression = { $_.Tag }; Descending = $true }
    )
    $keepTags = [System.Collections.Generic.HashSet[string]]::new(
        [System.StringComparer]::OrdinalIgnoreCase
    )
    [void]$keepTags.Add($CurrentTag)
    foreach ($entry in $sorted) {
        if ($keepTags.Count -ge $Keep) {
            break
        }
        [void]$keepTags.Add($entry.Tag)
    }
    $stale = @($sorted | Where-Object { -not $keepTags.Contains($_.Tag) })
    return [pscustomobject]@{
        KeepTags = [string[]]@($keepTags | Sort-Object)
        Stale = [object[]]$stale
    }
}

function Remove-StaleGiteeReleases([string]$CurrentTag, [int]$Keep) {
    Write-Output "Gitee retention policy: keep newest $Keep managed release(s), always including $CurrentTag."
    $plan = Get-GiteeRetentionPlan `
        -Releases @(Get-AllGiteeReleases) `
        -CurrentTag $CurrentTag `
        -Keep $Keep
    $stale = @($plan.Stale)
    if ($stale.Count -eq 0) {
        Write-Output "No old Gitee releases need cleanup; retained: $($plan.KeepTags -join ', ')"
        return
    }

    $staleTags = @($stale | ForEach-Object { $_.Tag } | Sort-Object -Unique)
    Write-Output "Removing old Gitee releases and tags: $($staleTags -join ', ')"
    $syncScript = Join-Path $PSScriptRoot "sync-gitee-git.ps1"
    & $syncScript `
        -Owner $Owner `
        -Repository $Repository `
        -Token $Token `
        -MainRef "" `
        -Tag "" `
        -DeleteTags $staleTags
    if (-not $?) {
        throw "Unable to remove old Gitee tags."
    }
    foreach ($old in $stale) {
        Remove-GiteeReleaseWithRetry -Id $old.Id -TagName $old.Tag
        Write-Output "Deleted old Gitee release: $($old.Tag)"
    }
    Write-Output "Gitee retention complete; retained: $($plan.KeepTags -join ', ')"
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

$releaseArtifacts = @($assetPath, $checksumPath)
$extraPackages = @(Get-ChildItem -LiteralPath $DistDir -File -Filter "heimowan-map-$version-*.zip" |
    Where-Object { $_.Name -ne $assetName } | Sort-Object Name)
foreach ($package in $extraPackages) {
    $extraChecksum = $package.FullName + ".sha256"
    if (-not (Test-Path -LiteralPath $extraChecksum -PathType Leaf)) {
        throw "Missing checksum for additional release package: $extraChecksum"
    }
    $releaseArtifacts += $package.FullName
    $releaseArtifacts += $extraChecksum
}
$signedManifests = @(
    "update-bluecg.json",
    "update-mainland-classic-3000.json",
    "update-bluecg-gathering.json",
    "update-mainland-classic-3000-gathering.json"
)
foreach ($manifestName in $signedManifests) {
    $signedPath = Join-Path $DistDir $manifestName
    if (-not (Test-Path -LiteralPath $signedPath -PathType Leaf)) {
        throw "Missing signed profile manifest: $signedPath"
    }
    $signed = Get-Content -LiteralPath $signedPath -Raw | ConvertFrom-Json
    if ([string]$signed.payload.version -ne $version -or [string]$signed.payload.tag -ne $Tag) {
        throw "Signed manifest $manifestName does not match release $Tag."
    }
    if ($manifestName -like "*-gathering.json") {
        $contentAsset = Join-Path $DistDir ([string]$signed.payload.asset.name)
        $contentChecksum = "$contentAsset.sha256"
        foreach ($requiredContent in @($contentAsset, $contentChecksum)) {
            if (-not (Test-Path -LiteralPath $requiredContent -PathType Leaf)) {
                throw "Missing content asset for ${manifestName}: $requiredContent"
            }
        }
        $releaseArtifacts += $contentAsset
        $releaseArtifacts += $contentChecksum
    }
    $releaseArtifacts += $signedPath
}
$releaseArtifacts += $manifestPath

$attachmentsUrl = "$apiBase/releases/$releaseId/attach_files"
$existingItems = @(Get-GiteeAttachments -AttachmentsUrl $attachmentsUrl)

foreach ($artifact in $releaseArtifacts) {
    $fileName = Split-Path -Leaf $artifact
    if (@($existingItems | Where-Object { $_.name -eq $fileName }).Count -gt 0) {
        Write-Output "Gitee attachment already exists, skipping: $fileName"
        continue
    }
    $uploaded = $null
    for ($attempt = 1; $attempt -le $MaxUploadAttempts; $attempt++) {
        try {
            $uploaded = Invoke-RestMethod `
                -Method Post `
                -Uri $attachmentsUrl `
                -Headers $headers `
                -Form @{ file = Get-Item -LiteralPath $artifact } `
                -TimeoutSec 900
            break
        } catch {
            $detail = Get-GiteeErrorMessage $_
            $status = Get-GiteeErrorStatus $_
            if (-not (Test-GiteeTransientFailure $status)) {
                throw "Unable to upload $fileName to Gitee: $detail"
            }
            $delaySeconds = if ($attempt -lt $MaxUploadAttempts) {
                [int][Math]::Min(30, 2 * [Math]::Pow(2, $attempt - 1))
            } else {
                2
            }
            Write-Output "Gitee upload for $fileName failed transiently (HTTP $status, attempt $attempt/$MaxUploadAttempts); checking attachment state in $delaySeconds seconds."
            Start-Sleep -Seconds $delaySeconds

            # A timeout can happen after Gitee has stored the file. Check before uploading it again.
            $confirmed = $false
            try {
                $existingItems = @(Get-GiteeAttachments -AttachmentsUrl $attachmentsUrl)
                $confirmed = @($existingItems | Where-Object { $_.name -eq $fileName }).Count -gt 0
            } catch {
                Write-Output "Unable to confirm $fileName after the transient upload failure: $($_.Exception.Message)"
            }
            if ($confirmed) {
                $uploaded = [pscustomobject]@{ name = $fileName }
                break
            }
            if ($attempt -ge $MaxUploadAttempts) {
                throw "Unable to upload $fileName to Gitee after $MaxUploadAttempts attempts: $detail"
            }
        }
    }
    if ($null -eq $uploaded -or $uploaded.name -ne $fileName) {
        throw "Gitee returned an unexpected attachment name for $fileName."
    }
    Write-Output "Uploaded Gitee attachment: $fileName"
    $existingItems += [pscustomobject]@{ name = $fileName }
}

$finalAttachments = @(Get-GiteeAttachments -AttachmentsUrl $attachmentsUrl)
foreach ($required in @($releaseArtifacts | ForEach-Object { Split-Path -Leaf $_ })) {
    if (@($finalAttachments | Where-Object { $_.name -eq $required }).Count -eq 0) {
        throw "Gitee release is missing attachment: $required"
    }
}

Remove-StaleGiteeReleases -CurrentTag $Tag -Keep $KeepReleases

Write-Output "Gitee release ready: https://gitee.com/$Owner/$Repository/releases/tag/$Tag"
Write-Output "Gitee release attachment size: $size"
Write-Output "Gitee release attachment SHA-256: $hash"
