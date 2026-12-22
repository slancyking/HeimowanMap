param(
    [Parameter(Mandatory = $true)][string]$Owner,
    [Parameter(Mandatory = $true)][string]$Repository,
    [Parameter(Mandatory = $true)][string]$Token,
    [string]$MainRef = "HEAD",
    [string]$Tag = "",
    [string[]]$AdditionalTags = @(),
    [string[]]$DeleteTags = @(),
    [switch]$ForceMain,
    [switch]$ForceTags,
    [int]$MaxAttempts = 5,
    [int]$GitTimeoutSeconds = 90
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($Owner) -or
    [string]::IsNullOrWhiteSpace($Repository) -or
    [string]::IsNullOrWhiteSpace($Token)) {
    throw "GITEE_OWNER, GITEE_REPO and GITEE_ACCESS_TOKEN are required."
}

$env:GIT_TERMINAL_PROMPT = "0"
$env:GCM_INTERACTIVE = "never"
$escapedToken = [uri]::EscapeDataString($Token)
$remote = "https://oauth2:$escapedToken@gitee.com/$Owner/$Repository.git"
$redactions = @($Token, $escapedToken)
$curlCommand = if ($IsWindows -or $env:OS -eq "Windows_NT") { "curl.exe" } else { "curl" }
$nullSink = if ($IsWindows -or $env:OS -eq "Windows_NT") { "NUL" } else { "/dev/null" }

function Protect-GitOutput([string]$Text) {
    foreach ($secret in $redactions) {
        if (-not [string]::IsNullOrEmpty($secret)) {
            $Text = $Text.Replace($secret, "<redacted>")
        }
    }
    return $Text
}

function Test-GiteeReachable {
    $probeUrl = "https://gitee.com/$Owner/$Repository.git/info/refs?service=git-receive-pack"
    $status = & $curlCommand -sS -o $nullSink -w "%{http_code}" --connect-timeout 8 --max-time 15 $probeUrl 2>$null
    return $LASTEXITCODE -eq 0 -and "$status" -match '^[1-5][0-9][0-9]$'
}

function Wait-GiteeReachable([int]$Attempts = 2) {
    for ($attempt = 1; $attempt -le $Attempts; $attempt++) {
        if (Test-GiteeReachable) {
            return $true
        }
        if ($attempt -lt $Attempts) {
            Start-Sleep -Seconds 3
        }
    }
    return $false
}

function Invoke-GitBounded([string[]]$Arguments, [int]$TimeoutSeconds) {
    $startInfo = [System.Diagnostics.ProcessStartInfo]::new()
    $startInfo.FileName = "git"
    foreach ($argument in $Arguments) {
        [void]$startInfo.ArgumentList.Add($argument)
    }
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true

    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $startInfo
    try {
        if (-not $process.Start()) {
            throw "Unable to start git."
        }
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($TimeoutSeconds * 1000)) {
            try { $process.Kill($true) } catch {}
            return [pscustomobject]@{ ExitCode = -1; TimedOut = $true; Output = "" }
        }
        $process.WaitForExit()
        $text = Protect-GitOutput ($stdout.Result + "`n" + $stderr.Result).Trim()
        return [pscustomobject]@{
            ExitCode = $process.ExitCode
            TimedOut = $false
            Output = $text
        }
    } finally {
        $process.Dispose()
    }
}

function Push-GiteeRef([string]$Label, [string]$RefSpec, [switch]$Force) {
    for ($attempt = 1; $attempt -le $MaxAttempts; $attempt++) {
        if (-not (Wait-GiteeReachable)) {
            Write-Warning "${Label}: Gitee is unreachable before attempt $attempt/$MaxAttempts."
        } else {
            Write-Output "$Label (attempt $attempt/$MaxAttempts)"
            $gitArguments = @(
                "-c", "credential.helper=",
                "-c", "http.lowSpeedLimit=1",
                "-c", "http.lowSpeedTime=30",
                "push"
            )
            if ($Force) {
                $gitArguments += "--force"
            }
            $gitArguments += @($remote, $RefSpec)
            $result = Invoke-GitBounded `
                -Arguments $gitArguments `
                -TimeoutSeconds $GitTimeoutSeconds
            if ($result.ExitCode -eq 0) {
                if (-not [string]::IsNullOrWhiteSpace($result.Output)) {
                    Write-Output $result.Output
                }
                Write-Output "$Label succeeded."
                return
            }
            if ($result.TimedOut) {
                Write-Warning "$Label timed out after $GitTimeoutSeconds seconds."
            } elseif (-not [string]::IsNullOrWhiteSpace($result.Output)) {
                Write-Warning "$Label failed with exit code $($result.ExitCode): $($result.Output)"
            } else {
                Write-Warning "$Label failed with exit code $($result.ExitCode)."
            }
        }
        if ($attempt -lt $MaxAttempts) {
            Start-Sleep -Seconds ([Math]::Min(20, 4 * $attempt))
        }
    }
    throw "$Label failed after $MaxAttempts attempts."
}

function Get-GiteeRemoteTags {
    for ($attempt = 1; $attempt -le $MaxAttempts; $attempt++) {
        if (-not (Wait-GiteeReachable)) {
            Write-Warning "List Gitee tags: Gitee is unreachable before attempt $attempt/$MaxAttempts."
        } else {
            $result = Invoke-GitBounded `
                -Arguments @("-c", "credential.helper=", "ls-remote", "--tags", $remote) `
                -TimeoutSeconds $GitTimeoutSeconds
            if ($result.ExitCode -eq 0) {
                return @(
                    $result.Output -split "`r?`n" |
                        ForEach-Object {
                            if ($_ -match '^[0-9a-fA-F]+\s+(refs/tags/.+)$') { $Matches[1] }
                        }
                )
            }
            if ($result.TimedOut) {
                Write-Warning "List Gitee tags timed out after $GitTimeoutSeconds seconds."
            } elseif (-not [string]::IsNullOrWhiteSpace($result.Output)) {
                Write-Warning "List Gitee tags failed with exit code $($result.ExitCode): $($result.Output)"
            } else {
                Write-Warning "List Gitee tags failed with exit code $($result.ExitCode)."
            }
        }
        if ($attempt -lt $MaxAttempts) {
            Start-Sleep -Seconds ([Math]::Min(20, 4 * $attempt))
        }
    }
    throw "Unable to list Gitee tags after $MaxAttempts attempts."
}

if (-not [string]::IsNullOrWhiteSpace($MainRef)) {
    Push-GiteeRef "Push main to Gitee" "$($MainRef):refs/heads/main" -Force:$ForceMain
}
$tagsToPush = @(
    @($Tag) + @($AdditionalTags) |
        Where-Object { -not [string]::IsNullOrWhiteSpace($_) } |
        Sort-Object -Unique
)
foreach ($syncTag in $tagsToPush) {
    Push-GiteeRef "Push tag $syncTag to Gitee" "refs/tags/${syncTag}:refs/tags/${syncTag}" -Force:$ForceTags
}
$tagsToDelete = @($DeleteTags | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Sort-Object -Unique)
if ($tagsToDelete.Count -gt 0) {
    $remoteTags = @(Get-GiteeRemoteTags)
    foreach ($oldTag in $tagsToDelete) {
        $tagRef = "refs/tags/$oldTag"
        if ($remoteTags -contains $tagRef) {
            Push-GiteeRef "Delete old tag $oldTag" ":$tagRef"
        } else {
            Write-Output "Gitee tag already absent: $oldTag"
        }
    }
}
Write-Output "Gitee git sync ready: https://gitee.com/$Owner/$Repository"
