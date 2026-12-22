param(
    [string]$OutputPath = (Join-Path $PSScriptRoot '..\crates\cg-app\src\china_ip_ranges.txt'),
    [string]$SourceUrl = 'https://ftp.apnic.net/stats/apnic/delegated-apnic-latest'
)

$ErrorActionPreference = 'Stop'

function ConvertTo-UInt32Network([string]$Address) {
    $bytes = [System.Net.IPAddress]::Parse($Address).GetAddressBytes()
    [Array]::Reverse($bytes)
    return [BitConverter]::ToUInt32($bytes, 0)
}

function ConvertTo-BigIntegerNetwork([string]$Address) {
    $bytes = [System.Net.IPAddress]::Parse($Address).GetAddressBytes()
    [Array]::Reverse($bytes)
    return [System.Numerics.BigInteger]::new([byte[]]$bytes)
}

$temporary = Join-Path ([System.IO.Path]::GetTempPath()) "delegated-apnic-$([Guid]::NewGuid().ToString('N')).txt"
try {
    & curl.exe -fsSL --connect-timeout 15 --max-time 120 -o $temporary $SourceUrl
    if ($LASTEXITCODE -ne 0) {
        throw "Unable to download APNIC delegation data (curl exit code $LASTEXITCODE)."
    }

    $ipv4 = [System.Collections.Generic.List[object]]::new()
    $ipv6 = [System.Collections.Generic.List[object]]::new()
    $seenIpv6 = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::OrdinalIgnoreCase)

    foreach ($line in [System.IO.File]::ReadLines($temporary)) {
        if ($line.StartsWith('#')) { continue }
        $fields = $line.Split('|')
        if ($fields.Length -lt 7 -or $fields[1] -ne 'CN') { continue }
        if ($fields[2] -eq 'ipv4') {
            $start = [uint64](ConvertTo-UInt32Network $fields[3])
            $count = [uint64]$fields[4]
            if ($count -gt 0) {
                $ipv4.Add([pscustomobject]@{ Start = $start; End = $start + $count - 1 })
            }
        } elseif ($fields[2] -eq 'ipv6') {
            $prefixLength = [int]$fields[4]
            if ($prefixLength -ge 0 -and $prefixLength -le 128) {
                $text = "$($fields[3].ToLowerInvariant())/$prefixLength"
                if ($seenIpv6.Add($text)) {
                    $ipv6.Add([pscustomobject]@{
                        Start = (ConvertTo-BigIntegerNetwork $fields[3])
                        Text = $text
                    })
                }
            }
        }
    }

    $mergedIpv4 = [System.Collections.Generic.List[object]]::new()
    foreach ($range in @($ipv4 | Sort-Object Start)) {
        if ($mergedIpv4.Count -eq 0 -or $range.Start -gt ($mergedIpv4[$mergedIpv4.Count - 1].End + 1)) {
            $mergedIpv4.Add([pscustomobject]@{ Start = $range.Start; End = $range.End })
        } elseif ($range.End -gt $mergedIpv4[$mergedIpv4.Count - 1].End) {
            $mergedIpv4[$mergedIpv4.Count - 1].End = $range.End
        }
    }

    $lines = [System.Collections.Generic.List[string]]::new()
    $lines.Add("# Mainland China (APNIC CN) IP ranges generated $([DateTime]::UtcNow.ToString('yyyy-MM-dd')).")
    $lines.Add("# Source: $SourceUrl")
    $lines.Add('# Regenerate with tools/generate-china-ip-ranges.ps1.')
    $lines.Add('# v4 entries are inclusive unsigned 32-bit integer ranges.')
    foreach ($range in $mergedIpv4) {
        $lines.Add("v4 $($range.Start) $($range.End)")
    }
    foreach ($allocation in @($ipv6 | Sort-Object Start)) {
        $lines.Add("v6 $($allocation.Text)")
    }

    $resolvedOutput = [System.IO.Path]::GetFullPath($OutputPath)
    $outputDirectory = [System.IO.Path]::GetDirectoryName($resolvedOutput)
    [System.IO.Directory]::CreateDirectory($outputDirectory) | Out-Null
    [System.IO.File]::WriteAllLines($resolvedOutput, $lines, [System.Text.UTF8Encoding]::new($false))
    Write-Output "Wrote $($mergedIpv4.Count) IPv4 ranges and $($ipv6.Count) IPv6 prefixes to $resolvedOutput"
} finally {
    if (Test-Path -LiteralPath $temporary) {
        Remove-Item -LiteralPath $temporary -Force
    }
}
