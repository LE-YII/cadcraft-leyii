#requires -Version 7.2
<#
.SYNOPSIS
  Replay the local, read-only view benchmark. Never save or export a drawing.
.EXAMPLE
  ./packaging/windows/test-view.ps1 -Suite view-0055-v1 -Id 0055
#>
[CmdletBinding()]
param(
    [ValidatePattern('^[a-zA-Z0-9_-]{1,48}$')][string]$Suite = 'view-0055-v1',
    [ValidatePattern('^[0-9]{4,8}$')][string]$Id = '0055',
    [ValidateRange(30,600)][int]$TimeoutSeconds = 120
)
$ErrorActionPreference = 'Stop'
$root = Join-Path $env:LOCALAPPDATA 'CADCraft-leyii/drawing-tests'
$dir = Join-Path $root "suites/$Suite"
$manifest = Join-Path $dir 'results.csv'
if ((Get-FileHash -LiteralPath $manifest).Hash -ne (Get-Content -Raw -LiteralPath "$dir/manifest.sha256").Trim()) { throw 'Suite manifest mismatch' }
$cases = @(Import-Csv -LiteralPath $manifest | Where-Object Id -eq $Id)
if ($cases.Count -ne 1) { throw 'Expected one pinned sample' }
$case = $cases[0]
$file = Get-Item -LiteralPath $case.Source
if (!$file.IsReadOnly -or $file.Extension -ne '.dwg' -or $file.DirectoryName -ne $dir -or ($file.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
    throw 'Only a read-only DWG snapshot inside the local suite is accepted'
}
if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne $case.Hash) { throw 'Drawing mismatch' }
Push-Location "$PSScriptRoot/../.."
try {
    # Resolve exact artifacts from Cargo rather than running a stale hashed test binary.
    function Build-Artifact([string]$name, [string[]]$arguments) {
        $artifact = & cargo @arguments --locked --message-format=json-render-diagnostics | ForEach-Object {
            $msg = $_ | ConvertFrom-Json -AsHashtable
            if ($msg.reason -eq 'compiler-artifact' -and $msg.target.name -eq $name -and $msg.executable) { $msg.executable }
        }
        if ($LASTEXITCODE -or !$artifact) { throw "Could not build $name" }
        return $artifact
    }
    $cli = Build-Artifact 'cadcraft-cli' @('build','-p','cadcraft-cli','--bin','cadcraft-cli')
    $test = Build-Artifact 'view_perf' @('test','-p','cadcraft-ui-egui','--test','view_perf','--no-run')
    $out = New-Item -ItemType Directory -Path (Join-Path $root ('view-' + (Get-Date -Format 'yyyyMMdd-HHmmss-fff')))
    $start = [Diagnostics.ProcessStartInfo]::new($test)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['CADCRAFT_VIEW_SAMPLE'] = $file.FullName
    $start.Environment['CADCRAFT_VIEW_CLI'] = $cli
    $start.Arguments = '--ignored --exact large_drawing_touch --nocapture'
    $proc = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $proc.StandardOutput.ReadToEndAsync()
        $stderr = $proc.StandardError.ReadToEndAsync()
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $peak = 0L
        while (!$proc.WaitForExit(100)) {
            $proc.Refresh()
            $peak = [Math]::Max($peak, $proc.PeakWorkingSet64)
            if ($clock.Elapsed.TotalSeconds -gt $TimeoutSeconds) { throw 'View test timed out' }
        }
        $log = @("$Suite / $Id", $stdout.Result, $stderr.Result, ('Peak test working set (excludes DWG worker): {0:F1} MiB' -f ($peak / 1MB)))
        $log | Tee-Object -FilePath "$out/view.txt"
        Write-Host "Report: $out/view.txt"
        if ($proc.ExitCode -or $stdout.Result -notmatch 'test result: ok\. 1 passed') { throw 'View test failed or did not run' }
    } finally {
        if (!$proc.HasExited) { $proc.Kill($true); $proc.WaitForExit() }
        $proc.Dispose()
        if ((Get-FileHash -LiteralPath $file.FullName).Hash -ne $case.Hash) { throw 'Drawing changed' }
    }
} finally { Pop-Location }
