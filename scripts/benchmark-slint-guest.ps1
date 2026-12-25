param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Only disposable GitHub-hosted Windows runners may execute this experiment.'
}
$exePath = (Resolve-Path -LiteralPath $Exe).Path
$root = Join-Path $env:RUNNER_TEMP 'paste3000-native-lab'
New-Item -Force -ItemType Directory -Path $root | Out-Null
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    @{status='skipped';reason='no interactive desktop'} | ConvertTo-Json | Set-Content slint-benchmark.json
    exit 0
}
function Wait-Event($App,[string]$Log,[string]$Name) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $App.Refresh()
        if (Test-Path -LiteralPath $Log) {
            foreach ($line in Get-Content -LiteralPath $Log) {
                try { $e = $line | ConvertFrom-Json } catch { continue }
                if ($e.event -eq $Name) { return $e }
            }
        }
        if ($App.HasExited) { throw "Prototype exited before event $Name (code $($App.ExitCode))." }
        Start-Sleep -Milliseconds 100
    } while ($clock.Elapsed.TotalSeconds -lt 75)
    throw "Timed out waiting for $Name."
}
function Sample([int]$AppId) {
    $p = Get-Process -Id $AppId
    $all = @(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name)
    $known = [Collections.Generic.HashSet[int]]::new()
    [void]$known.Add($AppId)
    do {
        $count = $known.Count
        foreach ($proc in $all) {
            if ($known.Contains([int]$proc.ParentProcessId)) { [void]$known.Add([int]$proc.ProcessId) }
        }
    } while ($count -ne $known.Count)
    $children = @($all | Where-Object { $_.ProcessId -ne $AppId -and $known.Contains([int]$_.ProcessId) })
    [pscustomobject]@{privateBytes=$p.PrivateMemorySize64;workingSetBytes=$p.WorkingSet64;cpuSeconds=$p.CPU;childCount=$children.Count;webViewChildren=@($children | Where-Object Name -eq 'msedgewebview2.exe').Count}
}
Compress-Archive -LiteralPath $exePath -DestinationPath (Join-Path $root 'prototype.zip') -Force
$results = @()
for ($trial=1;$trial -le 3;$trial++) {
    $log = Join-Path $root "trial-$trial.jsonl"
    $err = Join-Path $root "trial-$trial.stderr"
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $app = Start-Process -FilePath $exePath -ArgumentList '--guest-benchmark' -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError $err
    try {
        $ready = Wait-Event $app $log 'ready'
        $externalReadyMs = $sw.ElapsedMilliseconds
        Start-Sleep -Seconds 2
        $idleStart = Sample $app.Id
        Start-Sleep -Seconds 10
        $idleEnd = Sample $app.Id
        $first = Wait-Event $app $log 'first_open'
        $search = Wait-Event $app $log 'search_select'
        Start-Sleep -Seconds 2
        $visible = Sample $app.Id
        if (!$first.visible -or $search.matches -ne 1) { throw 'Visible/search check failed.' }
        $hiddenEvent = Wait-Event $app $log 'hidden'
        Start-Sleep -Seconds 10
        $hidden = Sample $app.Id
        $reopen = Wait-Event $app $log 'reopen'
        if (!$reopen.visible) { throw 'Reopen not visible.' }
        $done = Wait-Event $app $log 'finished'
        if (!$app.WaitForExit(10000) -or $app.ExitCode -ne 0) { throw 'Prototype failed to quit.' }
        $results += @{trial=$trial;externalReadyMs=$externalReadyMs;ready=$ready;firstOpen=$first;searchSelect=$search;idleStart=$idleStart;idleEnd=$idleEnd;visible=$visible;hidden=$hidden;hiddenEvent=$hiddenEvent;reopen=$reopen;finished=$done}
        if ($idleStart.webViewChildren -or $idleEnd.webViewChildren -or $visible.webViewChildren -or $hidden.webViewChildren) { throw 'Unexpected WebView subprocess.' }
    } finally {
        $app.Refresh()
        if (!$app.HasExited) { Stop-Process -Id $app.Id -Force; $app.WaitForExit() }
        if (Test-Path -LiteralPath $err) { Get-Content -LiteralPath $err }
    }
}
@{status='collected';version='0.6.0-alpha.1';scope='UI-only synthetic 10000 rows; no watcher/SQLite/OCR/MCP/sync; show return is not first paint/hotkey; foreground sample not controlled target; no clipboard';executableBytes=(Get-Item -LiteralPath $exePath).Length;compressedExeZipBytes=(Get-Item -LiteralPath (Join-Path $root 'prototype.zip')).Length;trials=$results} | ConvertTo-Json -Depth 9 | Set-Content -LiteralPath slint-benchmark.json -Encoding UTF8
Get-Content -LiteralPath slint-benchmark.json
