# Only fixed classifications and counters may leave the disposable guest.
function Get-CaptureGuestReason([string]$StderrPath) {
    $tail=Get-Content -LiteralPath $StderrPath -Tail 12 -ErrorAction SilentlyContinue
    if (!$tail) { return 'unavailable' }
    switch -Regex ($tail -join [Environment]::NewLine) {
        'existing fixture|existing history' { return 'existing-profile' }
        'RegisterHotKey|WM_HOTKEY|SendInput|hotkey trigger' { return 'hotkey' }
        'Slint activation|missing Slint HWND|pre-activation|did not hide' { return 'panel-focus' }
        'Slint selection|selection row|selection ingest|captured row' { return 'selection' }
        'IME composition|composition callback' { return 'composition' }
        'format receiver|format target' { return 'format-transfer' }
        'editor foreground|editor is not foreground' { return 'editor-focus' }
        'pasted editor|selection range|refused paste|WM_PASTE' { return 'paste' }
        'AddClipboardFormatListener' { return 'listener-register' }
        'RemoveClipboardFormatListener|DestroyWindow|listener stopped|listener shutdown' { return 'listener-stop' }
        'timed out.*(WM_CLIPBOARDUPDATE|clipboard|listener)' { return 'listener-timeout' }
        'clipboard ownership|another owner' { return 'clipboard-owner' }
        'clipboard|SetClipboardData|GlobalAlloc|GlobalLock' { return 'clipboard' }
        '10k FTS result mismatch' { return 'fts' }
        'capture identity, FTS or use count mismatch|synthetic reset count' { return 'persistence' }
        'commit notification|capture identity|list count mismatch|projected Slint model' { return 'refresh' }
        'Sqlite|Database[(]|PoolClosed|PoolTimedOut|migration' { return 'sqlite' }
        'populated redraw|frame timeout|winit|Slint' { return 'window' }
        'panicked at' { return 'panic' }
        default { return 'unknown' }
    }
}

function Write-CaptureFailure(
    [string]$Path, [string]$Stage, [int]$ValidatedSamples,
    [Management.Automation.ErrorRecord]$Failure, [string]$StderrPath, [Nullable[int]]$ExitCode
) {
    $reason=switch -Regex ($Failure.Exception.Message) {
        'exited before' { 'early-exit'; break }
        'timeout' { 'timeout'; break }
        'nonzero exit' { 'exit-code'; break }
        'foreground' { 'foreground'; break }
        'browser|WebView' { 'browser'; break }
        'process tree' { 'process-tree'; break }
        'window|monitor|client|screenshot' { 'screenshot'; break }
        'sampling duration' { 'soak-duration'; break }
        'sample|missing .* marker|contract|numeric field' { 'sample-contract'; break }
        default { 'unexpected' }
    }
    $guest=Get-CaptureGuestReason $StderrPath
    $line=$Failure.InvocationInfo.ScriptLineNumber
    $summary=[ordered]@{
        syntheticOnly=$true; pass=$false; stage=$Stage; validatedSamples=$ValidatedSamples
        scriptLine=$line; reason=$reason; guestReason=$guest; exitCode=$ExitCode
    }
    Write-Output "M2_CAPTURE_FAIL stage=$Stage samples=$ValidatedSamples line=$line reason=$reason guest=$guest exit=$ExitCode"
    $summary | ConvertTo-Json | Set-Content -LiteralPath $Path -Encoding utf8NoBOM
}
