param([Parameter(Mandatory = $true)][string]$BaselineDir,
      [Parameter(Mandatory = $true)][string]$CandidateDir)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Benchmark is restricted to a disposable GitHub-hosted Windows runner.'
}
$appProfile = Join-Path $env:LOCALAPPDATA 'app.pasteatlas.desktop'
$resolvedParent = (Resolve-Path -LiteralPath $env:LOCALAPPDATA).Path
if ([IO.Path]::GetFullPath($appProfile) -ne (Join-Path $resolvedParent 'app.pasteatlas.desktop')) {
    throw 'Unexpected app profile path.'
}
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    Write-Host 'BENCHMARK SKIPPED: host has no interactive desktop session.'
    @{ status = 'skipped'; reason = 'no interactive desktop' } | ConvertTo-Json | Set-Content benchmark.json
    exit 0
}

function Get-InstallEntries {
    @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
      'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*',
      'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*') |
        ForEach-Object { Get-ItemProperty -Path $_ -ErrorAction SilentlyContinue } |
        Where-Object { $_.DisplayName -eq 'PasteAtlas' }
}
function Invoke-Setup([string]$File) {
    $p = Start-Process -FilePath $File -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($p.ExitCode -ne 0) { throw "Setup exit $($p.ExitCode)" }
}
function Get-TreeSnapshot([int]$RootId) {
    $all = @(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name)
    $known = [Collections.Generic.HashSet[int]]::new()
    [void]$known.Add($RootId)
    do {
        $previous = $known.Count
        foreach ($proc in $all) {
            if ($known.Contains([int]$proc.ParentProcessId)) { [void]$known.Add([int]$proc.ProcessId) }
        }
    } while ($previous -ne $known.Count)
    foreach ($procId in $known) {
        $p = Get-Process -Id $procId -ErrorAction SilentlyContinue
        if ($p) {
            [pscustomobject]@{ id = $p.Id; name = $p.ProcessName; cpuSeconds = $p.CPU; privateBytes = $p.PrivateMemorySize64 }
        }
    }
}
function Get-ReadyMarker {
    if (!(Test-Path -LiteralPath $appProfile -PathType Container)) { return $false }
    $logs = Get-ChildItem -LiteralPath $appProfile -Filter '*.log' -File -Recurse -ErrorAction SilentlyContinue
    foreach ($log in $logs) {
        if (Select-String -LiteralPath $log.FullName -SimpleMatch 'clipboard watcher started' -Quiet) { return $true }
    }
    return $false
}
function Invoke-Version([string]$Version,[string]$ArtifactDir) {
    if (@(Get-InstallEntries).Count -ne 0 -or (Test-Path -LiteralPath $appProfile)) { throw 'Guest is not clean.' }
    $setup = @(Get-ChildItem -LiteralPath $ArtifactDir -File -Filter '*-setup.exe')
    if ($setup.Count -ne 1) { throw 'Expected one verified installer.' }
    Invoke-Setup $setup[0].FullName
    $entries = @(Get-InstallEntries)
    if ($entries.Count -ne 1 -or $entries[0].DisplayVersion -ne $Version) { throw 'Unexpected installed version.' }
    $installDir = ([string]$entries[0].InstallLocation).Trim().Trim('"')
    if ($installDir -notmatch '^[A-Za-z]:\\') { throw 'Invalid registered install path.' }
    $installDir = (Resolve-Path -LiteralPath $installDir).Path
    $exe = Join-Path $installDir 'PasteAtlas.exe'
    $exeBytes = (Get-Item -LiteralPath $exe).Length
    $guestRoot = Join-Path $env:RUNNER_TEMP ("paste3000-benchmark-" + $Version)
    New-Item -Force -ItemType Directory -Path $guestRoot | Out-Null
    $trials = @()
    for ($trial=1; $trial -le 3; $trial++) {
        if (Test-Path -LiteralPath $appProfile) {
            # Only the exact app-specific profile in this fresh CI guest is moved.
            Move-Item -LiteralPath $appProfile -Destination (Join-Path $guestRoot "profile-before-$trial")
        }
        $sw = [Diagnostics.Stopwatch]::StartNew()
        $app = Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
        try {
            $ready = $false
            while ($sw.Elapsed.TotalSeconds -lt 30 -and !$app.HasExited) {
                if (Get-ReadyMarker) { $ready = $true; break }
                Start-Sleep -Milliseconds 100
            }
            if (!$ready) {
                $trials += @{ trial = $trial; status = 'watcher_not_observed'; elapsedMs = $sw.ElapsedMilliseconds }
                break
            }
            $readyMs = $sw.ElapsedMilliseconds
            Start-Sleep -Seconds 15
            $before = @(Get-TreeSnapshot $app.Id)
            Start-Sleep -Seconds 30
            $after = @(Get-TreeSnapshot $app.Id)
            $main0 = $before | Where-Object id -eq $app.Id | Select-Object -First 1
            $main1 = $after | Where-Object id -eq $app.Id | Select-Object -First 1
            if (!$main0 -or !$main1) { throw 'App exited during idle sample.' }
            $webBefore = @($before | Where-Object name -eq 'msedgewebview2')
            $webAfter = @($after | Where-Object name -eq 'msedgewebview2')
            $webCpuDelta = 0.0
            foreach ($p1 in $webAfter) {
                $p0 = $webBefore | Where-Object id -eq $p1.id | Select-Object -First 1
                if ($p0) { $webCpuDelta += $p1.cpuSeconds - $p0.cpuSeconds }
            }
            $trials += @{
                trial = $trial; status = 'ready'; watcherReadyMs = $readyMs;
                mainPrivateBytes = $main1.privateBytes; mainCpuDelta30s = $main1.cpuSeconds - $main0.cpuSeconds;
                attributedWebViewPrivateBytes = [long](($webAfter | Measure-Object privateBytes -Sum).Sum);
                webViewCount = $webAfter.Count; attributableStableWebViewCpuDelta30s = $webCpuDelta
            }
        } finally {
            if (!$app.HasExited) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
            Start-Sleep -Seconds 2
        }
    }
    Invoke-Setup (Join-Path $installDir 'uninstall.exe')
    if (@(Get-InstallEntries).Count -ne 0) { throw 'Uninstall did not remove installation entry.' }
    if (Test-Path -LiteralPath $appProfile) {
        Move-Item -LiteralPath $appProfile -Destination (Join-Path $guestRoot 'profile-final')
    }
    return @{ version = $Version; setupBytes = $setup[0].Length; executableBytes = $exeBytes; trials = $trials }
}
$results = @()
$results += Invoke-Version '0.4.0' $BaselineDir
$results += Invoke-Version '0.5.0' $CandidateDir
@{status='collected'; environment='GitHub-hosted Windows VM; empty app profile each trial; process startup only; 100ms polling; no user clipboard, no active hotkey/open/close measurement'; results=$results} |
    ConvertTo-Json -Depth 8 | Set-Content -LiteralPath benchmark.json -Encoding UTF8
Get-Content -LiteralPath benchmark.json
