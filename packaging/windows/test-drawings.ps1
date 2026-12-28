#requires -Version 7.2
<#
.SYNOPSIS
  Local drawing regression check. Only copies go to cadcraft-cli. Reports and paths stay local.
.EXAMPLE
  ./packaging/windows/test-drawings.ps1 -Roots E:\Samples,E:\More
.EXAMPLE
  ./packaging/windows/test-drawings.ps1 -Replay ./results.csv -FailedOnly
#>
[CmdletBinding(DefaultParameterSetName='Replay')]
param(
    [Parameter(Mandatory, ParameterSetName='Sample')][string[]]$Roots,
    [Parameter(ParameterSetName='Sample')][ValidateRange(1,1000)][int]$PerRoot = 5,
    [Parameter(ParameterSetName='Sample')][ValidateRange(1,1024)][int]$MaxMiB = 32,
    [Parameter(ParameterSetName='Replay')][string]$Replay,
    [Parameter(ParameterSetName='Replay')][Parameter(ParameterSetName='Suite')][switch]$FailedOnly,
    [Parameter(Mandatory, ParameterSetName='Suite')][ValidatePattern('^[a-zA-Z0-9_-]{1,48}$')][string]$Suite,
    [Parameter(ParameterSetName='Suite')][switch]$Compare,
    [Parameter(ParameterSetName='Suite')][ValidatePattern('^[0-9]{4,8}$')][string[]]$OnlyId,
    [Parameter(ParameterSetName='Replay')][Parameter(ParameterSetName='Sample')][ValidatePattern('^[a-zA-Z0-9_-]{1,48}$')][string]$PinAs,
    [ValidateRange(1,3600)][int]$TimeoutSeconds = 90,
    [string]$Cli,
    [switch]$RequireNative,
    [switch]$CI
)
$ErrorActionPreference = 'Stop'
$cache = Join-Path $env:LOCALAPPDATA 'CADCraft-leyii/drawing-tests'
if ($Compare -and $RequireNative) { throw 'Baseline comparison and native verification are separate checks.' }
if ($Suite) {
    $Replay = Join-Path $cache "suites/$Suite/results.csv"
    $checksum = Join-Path $cache "suites/$Suite/manifest.sha256"
    if ((Get-FileHash -LiteralPath $Replay).Hash -ne (Get-Content -LiteralPath $checksum -Raw).Trim()) {
        throw 'Suite manifest has changed. Check the original reference run.'
    }
}
if ($PinAs) {
    $pinned = Join-Path $cache "suites/$PinAs"
    if (Test-Path -LiteralPath $pinned) { throw 'Suite already exists. Use a new versioned name.' }
}
$lastSample = Join-Path $cache 'last-sample.csv'
if ($PSCmdlet.ParameterSetName -eq 'Replay' -and !$Replay) {
    if (!(Test-Path -LiteralPath $lastSample)) { throw 'First run: supply -Roots or -Replay <results.csv>' }
    $Replay = $lastSample
}
$allowed = if ($RequireNative) { @('Pass') } else { @('Pass','Compatibility') }
if ($Compare) { $allowed += 'KnownDifferences' }
$repo = (Resolve-Path "$PSScriptRoot/../..").Path
if (!$Cli) {
    Push-Location $repo
    try {
        cargo build --locked --quiet -p cadcraft-cli
        if ($LASTEXITCODE) { throw 'cadcraft-cli build failed' }
        $target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
        $Cli = (Resolve-Path -LiteralPath "$target/debug/cadcraft-cli.exe").Path
    } finally { Pop-Location }
}
$Cli = (Resolve-Path -LiteralPath $Cli).Path
$run = Join-Path $cache ((Get-Date -Format 'yyyyMMdd-HHmmss-fff') + '-' + [guid]::NewGuid().ToString('N').Substring(0,6))
$null = New-Item -ItemType Directory -Path $run
Write-Host "Report: $run"

function Select-Drawings {
    $seen = @{}
    foreach ($root in $Roots) {
        $files = @(Get-ChildItem -LiteralPath $root -File -Recurse -Attributes !ReparsePoint |
            Where-Object { $_.Extension -in '.dwg','.dxf' -and $_.Length -gt 0 -and $_.Length -le $MaxMiB * 1MB } |
            Sort-Object Length,FullName)
        if (!$files.Count) { throw "No eligible drawings in $root" }
        # Reserve a slot for rare DXF files, then sample across the DWG size distribution.
        $dwg = @($files | Where-Object Extension -eq '.dwg')
        $dxf = @($files | Where-Object Extension -eq '.dxf')
        $ordered = @(
            if ($dxf.Count) { $dxf[0] }
            $n = [Math]::Min($dwg.Count, $PerRoot - [int]($dxf.Count -gt 0))
            for ($i=0; $i -lt $n; $i++) {
                $dwg[[int][Math]::Floor(($i + 0.5) * $dwg.Count / $n)]
            }
            # Fill gaps if another backup had the same bytes.
            $files
        )
        $picked = 0
        $visited = @{}
        foreach ($file in $ordered) {
            if ($visited.ContainsKey($file.FullName)) { continue }
            $visited[$file.FullName] = $true
            $hash = (Get-FileHash -LiteralPath $file.FullName -Algorithm SHA256).Hash
            if ($seen.ContainsKey($hash)) { continue }
            $seen[$hash] = $true
            [pscustomobject]@{Source=$file.FullName; Hash=$hash}
            if (++$picked -ge $PerRoot) { break }
        }
        Write-Host "$($files.Count) eligible, $picked selected"
    }
}

# CLI --baseline covers both output formats. For this same-format, isolated runner
# pin the read and reopen tallies per input hash (including representation changes).
function Get-Metrics($file, $route) {
    $metrics = @{}
    foreach ($pair in @(@('read',$file.read.totals), @('saved',$route.comparison.totals))) {
        foreach ($category in $pair[1].Keys) {
            foreach ($change in 'lost','added','changed') {
                $value = [long]$pair[1][$category][$change]
                if ($value) { $metrics["$($pair[0]).$category.$change"] = $value }
            }
        }
    }
    return $metrics
}

function Invoke-Roundtrip($copy, $dir, $dwg) {
    $info = [Diagnostics.ProcessStartInfo]::new($Cli)
    $info.WorkingDirectory = $dir
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.Environment['CADCRAFT_CORPUS_STRICT'] = '1'
    foreach ($arg in 'roundtrip',$copy,'--same-format','--out',"$dir/report") { $info.ArgumentList.Add($arg) }
    if ($dwg) { $info.ArgumentList.Add('--require-native-dwg') }
    $proc = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $proc.StandardOutput.ReadToEndAsync()
        $stderr = $proc.StandardError.ReadToEndAsync()
        if (!$proc.WaitForExit($TimeoutSeconds * 1000)) {
            $proc.Kill($true)
            $proc.WaitForExit()
            return 'Timeout'
        }
        $stdout.Result + $stderr.Result | Set-Content -LiteralPath "$dir/cli.log"
        return $proc.ExitCode
    } finally { $proc.Dispose() }
}

$cases = if ($Replay) {
    Import-Csv -LiteralPath $Replay | Where-Object { !$FailedOnly -or $_.Status -notin $allowed }
} else { Select-Drawings }
if ($OnlyId) {
    $cases = @($cases | Where-Object Id -In $OnlyId)
    if ($cases.Count -ne $OnlyId.Count) { throw 'Missing, duplicate or filtered-out case ID' }
}
if (!$cases) { throw 'No drawings selected' }
if ($PinAs -and @($cases | ForEach-Object Hash | Sort-Object -Unique).Count -ne @($cases).Count) {
    throw 'Cannot pin duplicate drawings. Select one source per SHA-256.'
}
$index = 0
$results = foreach ($case in $cases) {
    $id = '{0:D4}' -f (++$index)
    if ($Replay -and $case.Id -match '^[0-9]{4,8}$') { $id = $case.Id }
    $dir = (New-Item -ItemType Directory -Path "$run/$id").FullName
    $ext = [IO.Path]::GetExtension($case.Source).ToLowerInvariant()
    $copy = "$dir/input$ext"
    $row = [ordered]@{
        Id=$id; Status='Error'; Version=''; Reader=''; Admission=''; Edit=''
        ReadDifferences=$false; ReadLost=0; Changes=''; GeometryChanged=0; Regression=''; Metrics=''; Seconds=0; Hash=$case.Hash; Source=$case.Source
    }
    $timer = [Diagnostics.Stopwatch]::StartNew()
    try {
        if ($ext -notin '.dwg','.dxf') { throw 'Expected DWG or DXF' }
        [IO.File]::Copy($case.Source, $copy)
        if ((Get-FileHash -LiteralPath $copy).Hash -ne $case.Hash) { throw 'Source changed since selection' }
        $code = Invoke-Roundtrip $copy $dir ($ext -eq '.dwg')
        if ($code -eq 'Timeout') { $row.Status = 'Timeout' }
        else {
            $report = Get-Content -LiteralPath "$dir/report/report.json" -Raw | ConvertFrom-Json -AsHashtable
            if ($report.files.Count -ne 1) { throw 'Missing single-file report' }
            $f = $report.files[0]
            $row.Version = $f.version
            $row.Reader = $f.dwgReader
            $row.Admission = $f.dwgAdmission
            $row.Edit = $f.dwgEditProbe
            $row.ReadDifferences = $f.read.totals.Count -gt 0
            $row.ReadLost = [long]$f.read.totals.read.lost
            $row.Status = if ($f.openError) { 'OpenError' }
                elseif ($f.format -ne $ext.Substring(1) -or $f.routes.Count -ne 1) { 'UnexpectedFormat' }
                else {
                    $route = $f.routes[0]
                    $row.Changes = $route.comparison.totals.Keys -join ','
                    $row.GeometryChanged = [long]$route.comparison.totals.geometry.changed
                    $metrics = Get-Metrics $f $route
                    $row.Metrics = ConvertTo-Json -InputObject $metrics -Compress
                    if ($Compare -and $case.Metrics) {
                        $before = ConvertFrom-Json -InputObject $case.Metrics -AsHashtable
                        $worse = @(
                            foreach ($key in $metrics.Keys) {
                                if ($metrics[$key] -gt [long]$before[$key]) { $key }
                            }
                            if ($case.Reader -like 'native*' -and $row.Reader -notlike 'native*') { 'native-reader' }
                            if ($case.Edit -eq 'ltscale-verified' -and $row.Edit -ne $case.Edit) { 'edit-probe' }
                        )
                        $row.Regression = $worse -join ','
                    }
                    if ($route.saveError) { 'SaveError' }
                    elseif ($route.reopenError) { 'ReopenError' }
                    elseif ($ext -eq '.dwg' -and $f.version -ne $route.dwgReopenVersion) { 'VersionChanged' }
                    elseif ($row.Regression) { 'Regression' }
                    elseif ($route.notWritten.Count) { 'NotWritten' }
                    elseif ($code -ne 0 -and !($code -eq 1 -and $f.dwgReader -like 'compatibility*')) { 'CheckFailed' }
                    elseif ($Compare -and !$case.Metrics) { 'NeedsBaseline' }
                    elseif ($route.comparison.totals.Count) {
                        if ($Compare) { 'KnownDifferences' } else { 'Differences' }
                    }
                    elseif ($code -eq 1 -and $ext -eq '.dwg' -and $f.dwgReader -like 'compatibility*') { 'Compatibility' }
                    else { 'Pass' }
                }
        }
    } catch { $_.Exception.Message | Set-Content -LiteralPath "$dir/error.log" }
    finally { if (Test-Path -LiteralPath $copy -PathType Leaf) { Remove-Item -LiteralPath $copy -Force } }
    $row.Seconds = [Math]::Round($timer.Elapsed.TotalSeconds,2)
    $result = [pscustomobject]$row
    $result | Export-Csv -LiteralPath "$run/results.csv" -Append -Encoding utf8BOM
    $result
}
if ($PinAs) {
    # Never replace an existing reference, even if another run finished first.
    $null = New-Item -ItemType Directory -Path $pinned
    Copy-Item -LiteralPath "$run/results.csv" -Destination $pinned
    (Get-FileHash -LiteralPath "$pinned/results.csv").Hash | Set-Content -LiteralPath "$pinned/manifest.sha256"
}
if (!$PinAs -and (!$Replay -or ($Replay -eq $lastSample -and !$FailedOnly))) { Copy-Item -LiteralPath "$run/results.csv" -Destination $lastSample -Force }
$failures = @($results | Where-Object Status -NotIn $allowed)
$summary = @(
    "Drawings: $(@($results).Count); failures: $($failures.Count); require native DWG: $($RequireNative.IsPresent)"
    $failures | Where-Object Status -NE 'Compatibility' | Sort-Object { $_.Changes -notmatch 'geometry' } |
        Select-Object -First 10 | ForEach-Object { "#$($_.Id) $($_.Status) $($_.Regression) $($_.Changes)" }
    $results | Group-Object Status,Admission | ForEach-Object { "$($_.Name): $($_.Count)" }
    "Geometry changes: $(($results | Measure-Object GeometryChanged -Sum).Sum)"
    "Read census differences: $(@($results | Where-Object ReadDifferences).Count); lower counts: $(@($results | Where-Object ReadLost -GT 0).Count)"
)
$ciExit = 0
if ($CI) {
    Write-Host 'Running cargo xtask ci; full log in ci.log'
    Push-Location $repo
    try {
        cargo xtask ci *> "$run/ci.log"
        $ciExit = $LASTEXITCODE
    } finally { Pop-Location }
    $summary += "cargo xtask ci exit: $ciExit"
    $summary += Select-String -LiteralPath "$run/ci.log" -Pattern '^test .* \.\.\. FAILED$','^  FAIL  ','^CI summary: all','^error(\[|:)' |
        Select-Object -First 10 | ForEach-Object { $_.Line.Substring(0, [Math]::Min(240, $_.Line.Length)) }
}
$summary | Set-Content -LiteralPath "$run/summary.txt"
$summary | Write-Host
if ($ciExit -or $failures.Count) { exit 1 }
exit 0
