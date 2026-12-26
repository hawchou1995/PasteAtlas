# Exercise failure reporting without starting a GUI, a guest or a listener.
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'native-capture-diagnostics.ps1')
$dir=[IO.Directory]::CreateTempSubdirectory('paste3000-errors-')
try {
    $errPath=Join-Path $dir.FullName 'guest.err'
    $file=Join-Path $dir.FullName 'failure.json'
    $cases=@(
        @('Error: "timed out waiting for WM_CLIPBOARDUPDATE"','listener-timeout'),
        @('Error: "AddClipboardFormatListener failed: 5"','listener-register'),
        @('Error: Database(SqliteError { code: 5, message: "private-marker" })','sqlite'),
        @('Error: "10k FTS result mismatch"','fts'),
        @('Error: "capture identity, FTS or use count mismatch"','persistence'),
        @('Error: "private-marker C:\profiles\private-marker"','unknown')
    )
    foreach ($case in $cases) {
        @('private-marker',$case[0]) | Set-Content -LiteralPath $errPath
        try { throw 'Guest exited before screenshot ready' } catch {
            $null=Write-CaptureFailure $file 'process-3-ready' 6 $_ $errPath 7
        }
        $json=Get-Content -Raw -LiteralPath $file
        $f=$json | ConvertFrom-Json
        if ($f.pass -ne $false -or !$f.syntheticOnly -or $f.guestReason -cne $case[1] -or
            $f.stage -cne 'process-3-ready' -or $f.reason -cne 'early-exit' -or
            $f.validatedSamples -ne 6 -or $f.exitCode -ne 7 -or $f.scriptLine -le 0 -or
            $json -match 'private-marker|profiles|guest.err') { throw 'Unexpected exit diagnostics' }
    }
    $missing=Join-Path $dir.FullName 'absent.err'
    try { throw 'Cannot verify unobscured foreground window' } catch {
        $null=Write-CaptureFailure $file 'soak-screenshot' 12 $_ $missing $null
    }
    $f=Get-Content -Raw -LiteralPath $file | ConvertFrom-Json
    if ($f.reason -ne 'foreground' -or $f.guestReason -ne 'unavailable' -or $null -ne $f.exitCode) { throw 'Screenshot classification failed' }
    try { throw 'private-marker with unexpected local path' } catch {
        $result=Write-CaptureFailure $file 'soak-sample' 12 $_ $missing $null
    }
    $json=Get-Content -Raw -LiteralPath $file
    if ("$result $json" -match 'private-marker|local path') { throw 'Untrusted error detail escaped' }
    if (($json | ConvertFrom-Json).reason -ne 'unexpected') { throw 'Unknown exception misclassified' }
    'PASS safe capture diagnostics: 6 guest errors, missing stderr, screenshot, untrusted exception'
} finally {
    $dir.Delete($true)
}
