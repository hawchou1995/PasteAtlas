$ErrorActionPreference = 'Stop'

$guestPath = Join-Path $PSScriptRoot 'test-native-ime-guest.ps1'
if (-not (Test-Path -LiteralPath $guestPath -PathType Leaf)) {
    throw "Missing guest script: $guestPath"
}
. $guestPath

foreach ($name in @('Test-NativeImeGuestGuard', 'Resolve-NativeImeOutcome', 'New-NativeImeReport')) {
    if ($null -eq (Get-Command $name -ErrorAction SilentlyContinue)) {
        throw "Pure contract function not loaded: $name"
    }
}

$script:passed = 0
function Assert-Contract([bool]$Condition, [string]$Name) {
    if (-not $Condition) { throw "Native IME pure contract failed: $Name" }
    $script:passed++
}

function New-GoodGuardArgs {
    return @{
        GitHubActions     = 'true'
        RunnerEnvironment = 'github-hosted'
        RunnerOs          = 'Windows'
        RunnerTemp        = 'C:\Users\runneradmin\AppData\Local\Temp'
        UserInteractive   = $true
        SessionId         = 1
        ApartmentState    = 'STA'
    }
}

$guardBase = New-GoodGuardArgs
Assert-Contract (Test-NativeImeGuestGuard @guardBase) 'valid hosted STA interactive guard accepted'

$guardMutations = @(
    @{ GitHubActions = 'false' },
    @{ GitHubActions = 'True' },
    @{ RunnerEnvironment = 'self-hosted' },
    @{ RunnerEnvironment = '' },
    @{ RunnerOs = 'Linux' },
    @{ RunnerOs = 'windows' },
    @{ RunnerTemp = 'relative\path' },
    @{ RunnerTemp = '\temp-only' },
    @{ RunnerTemp = '' },
    @{ UserInteractive = $false },
    @{ SessionId = 0 },
    @{ ApartmentState = 'MTA' },
    @{ ApartmentState = 'Unknown' }
)
foreach ($mutation in $guardMutations) {
    $case = New-GoodGuardArgs
    foreach ($key in $mutation.Keys) { $case[$key] = $mutation[$key] }
    Assert-Contract (-not (Test-NativeImeGuestGuard @case)) "guard rejects mutation $($mutation.Keys -join ',')"

    $accepted = Test-NativeImeGuestGuard `
        -GitHubActions $case.GitHubActions `
        -RunnerEnvironment $case.RunnerEnvironment `
        -RunnerOs $case.RunnerOs `
        -RunnerTemp $case.RunnerTemp `
        -UserInteractive $case.UserInteractive `
        -SessionId $case.SessionId `
        -ApartmentState $case.ApartmentState
    Assert-Contract (-not $accepted) "guard named invocation rejects mutation $($mutation.Keys -join ',')"
}

function New-GoodEvidence {
    return [ordered]@{
        layoutCount              = 3
        eastAsianLayoutCount     = 1
        eastAsianLanguageInstalled = $true
        preferredLanguage        = 'zh-CN'
        imeContext               = $true
        focusReady               = $true
        switched                 = $true
        imeOpen                  = $true
        composition              = $true
        compositionLength        = 5
        preeditIsolated          = $true
        candidate                = $true
        candidateCount           = 4
        committed                = $true
        committedNonAscii        = $true
        restored                 = $true
        physicalKeysOnly         = $true
        elapsedMs                = 1200
    }
}

$good = New-GoodEvidence
$passReport = New-NativeImeReport -Evidence $good
Assert-Contract ($passReport.status -eq 'pass' -and $passReport.stage -eq 'complete') 'complete genuine evidence passes'

$expectedKeys = @(
    'status', 'stage', 'reasonCode', 'layoutCount', 'eastAsianLayoutCount',
    'eastAsianLanguageInstalled', 'preferredLanguage', 'imeContext', 'focusReady',
    'switched', 'imeOpen', 'composition', 'compositionLength', 'preeditIsolated',
    'candidate', 'candidateCount', 'committed', 'committedNonAscii', 'restored',
    'physicalKeysOnly', 'elapsedMs'
)
Assert-Contract ((@($passReport.Keys) -join '|') -eq ($expectedKeys -join '|')) 'report schema is exact ordered whitelist'

$dirty = New-GoodEvidence
$dirty['rawText'] = 'RAW_SECRET_SENTINEL'
$dirty['compositionText'] = 'SECRET_PREEDIT_SENTINEL'
$dirty['path'] = 'C:\SECRET_PATH_SENTINEL'
$dirty['exceptionMessage'] = 'SECRET_EXCEPTION_SENTINEL'
$dirty['preferredLanguage'] = 'C:\evil\path.txt'
$cleanReport = New-NativeImeReport -Evidence $dirty
$cleanJson = $cleanReport | ConvertTo-Json -Depth 4
Assert-Contract ($cleanJson -notmatch 'SENTINEL' -and $cleanJson -notmatch 'evil' -and $cleanReport.preferredLanguage -eq 'auto') 'whitelist strips injected strings and paths'
Assert-Contract ($cleanReport.status -eq 'pass') 'extra keys cannot change pass decision'

$counterexamples = @(
    @{ name = 'ime context alone is not pass'; patch = @{ switched = $false; composition = $false; candidate = $false; committed = $false } },
    @{ name = 'unicode direct commit without preedit rejected'; patch = @{ composition = $false; compositionLength = 0; candidate = $false } },
    @{ name = 'ime context plus direct commit rejected'; patch = @{ composition = $false } },
    @{ name = 'composition flag with zero length rejected'; patch = @{ compositionLength = 0 } },
    @{ name = 'candidate flag with zero candidates rejected'; patch = @{ candidateCount = 0 } },
    @{ name = 'ascii only commit rejected'; patch = @{ committedNonAscii = $false } },
    @{ name = 'committed flag without non ascii commit rejected'; patch = @{ committedNonAscii = $false; candidate = $true; candidateCount = 2 } },
    @{ name = 'commit without candidate evidence rejected'; patch = @{ candidate = $false; candidateCount = 0 } },
    @{ name = 'preedit already in edit buffer rejected'; patch = @{ preeditIsolated = $false } },
    @{ name = 'non physical key synthesis rejected'; patch = @{ physicalKeysOnly = $false } },
    @{ name = 'not switched rejected'; patch = @{ switched = $false } },
    @{ name = 'focus not on own probe rejected'; patch = @{ focusReady = $false } },
    @{ name = 'ime context missing rejected'; patch = @{ imeContext = $false } },
    @{ name = 'zero layout inventory with claimed evidence rejected'; patch = @{ layoutCount = 0; eastAsianLayoutCount = 0 } },
    @{ name = 'restore failure cannot pass'; patch = @{ restored = $false } }
)
foreach ($item in $counterexamples) {
    $evidence = New-GoodEvidence
    foreach ($key in $item.patch.Keys) { $evidence[$key] = $item.patch[$key] }
    $report = New-NativeImeReport -Evidence $evidence
    Assert-Contract ($report.status -ne 'pass') $item.name
    Assert-Contract ($report.status -in @('unavailable', 'unverified')) "non-pass status domain for $($item.name)"
}

$noEngine = New-GoodEvidence
foreach ($key in @('composition', 'candidate', 'committed', 'switched', 'compositionLength', 'candidateCount')) {
    $noEngine[$key] = $(if ($key -like '*Length' -or $key -like '*Count') { 0 } else { $false })
}
$noEngine['layoutCount'] = 1
$noEngine['eastAsianLayoutCount'] = 0
$noEngineReport = New-NativeImeReport -Evidence $noEngine
Assert-Contract ($noEngineReport.status -eq 'unavailable' -and $noEngineReport.stage -eq 'probe-layouts') 'missing East Asian engine is unavailable, not pass'

$contradictory = New-GoodEvidence
$contradictory['layoutCount'] = 1
$contradictory['eastAsianLayoutCount'] = 0
$contradictoryReport = New-NativeImeReport -Evidence $contradictory
Assert-Contract ($contradictoryReport.status -eq 'unverified') 'missing engine plus claimed composition evidence is unverified, not unavailable'

$noRestoreReason = (New-NativeImeReport -Evidence ([ordered]@{
    layoutCount = 3; eastAsianLayoutCount = 1; eastAsianLanguageInstalled = $true
    preferredLanguage = 'zh-CN'; imeContext = $true; focusReady = $true; switched = $true
    imeOpen = $true; composition = $true; compositionLength = 5; preeditIsolated = $true
    candidate = $true; candidateCount = 3; committed = $true; committedNonAscii = $true
    restored = $false; physicalKeysOnly = $true; elapsedMs = 900
})).reasonCode
Assert-Contract ($noRestoreReason -eq 'original-layout-restore-unverified') 'restore failure has explicit reason code'

Write-Host "PASS native IME pure contract ($script:passed assertions)."
