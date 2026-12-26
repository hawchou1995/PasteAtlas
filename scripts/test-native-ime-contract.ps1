$ErrorActionPreference = 'Stop'

$guestPath = Join-Path $PSScriptRoot 'test-native-ime-guest.ps1'
if (-not (Test-Path -LiteralPath $guestPath -PathType Leaf)) {
    throw "Missing guest script: $guestPath"
}
. $guestPath

foreach ($name in @('Test-NativeImeGuestGuard', 'Test-NativeImeCandidateEvidence', 'Resolve-NativeImeOutcome', 'New-NativeImeReport')) {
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
        candidateSource          = 'imm'
        immCandidateEnumerated   = $true
        selectionAttemptCount    = 0
        selectionCommitCount     = 0
        physicalCommitObserved   = $false
        selectionPreeditVerified = $false
        selectionRepeatStable    = $false
        selectionDistinct        = $false
        committed                = $true
        committedNonAscii        = $true
        restored                 = $true
        physicalKeysOnly         = $true
        elapsedMs                = 1200
    }
}

function New-GoodKeySelectionEvidence {
    $evidence = New-GoodEvidence
    $evidence['candidateCount'] = 0
    $evidence['candidateSource'] = 'physical-selection'
    $evidence['immCandidateEnumerated'] = $false
    $evidence['selectionAttemptCount'] = 4
    $evidence['selectionCommitCount'] = 4
    $evidence['physicalCommitObserved'] = $true
    $evidence['selectionPreeditVerified'] = $true
    $evidence['selectionRepeatStable'] = $true
    $evidence['selectionDistinct'] = $true
    return $evidence
}

$good = New-GoodEvidence
$passReport = New-NativeImeReport -Evidence $good
Assert-Contract ($passReport.status -eq 'pass' -and $passReport.stage -eq 'complete') 'complete genuine evidence passes'
Assert-Contract ($passReport.candidateSource -eq 'imm' -and $passReport.immCandidateEnumerated) 'IMM pass reports imm candidateSource'

$keyPass = New-GoodKeySelectionEvidence
$keyPassReport = New-NativeImeReport -Evidence $keyPass
Assert-Contract ($keyPassReport.status -eq 'pass' -and $keyPassReport.stage -eq 'complete' -and $keyPassReport.reasonCode -eq 'verified') 'verified physical key selection passes without IMM list'
Assert-Contract ($keyPassReport.candidateSource -eq 'physical-selection' -and $keyPassReport.candidate -and -not $keyPassReport.immCandidateEnumerated -and $keyPassReport.candidateCount -eq 0) 'physical selection reports source and does not claim a system candidate list'

$expectedKeys = @(
    'status', 'stage', 'reasonCode', 'layoutCount', 'eastAsianLayoutCount',
    'eastAsianLanguageInstalled', 'preferredLanguage', 'imeContext', 'focusReady',
    'switched', 'imeOpen', 'composition', 'compositionLength', 'preeditIsolated',
    'candidate', 'candidateCount', 'candidateSource', 'immCandidateEnumerated',
    'selectionAttemptCount', 'selectionCommitCount', 'physicalCommitObserved',
    'selectionPreeditVerified', 'selectionRepeatStable', 'selectionDistinct',
    'committed', 'committedNonAscii', 'restored',
    'physicalKeysOnly', 'elapsedMs'
)
Assert-Contract ((@($passReport.Keys) -join '|') -eq ($expectedKeys -join '|')) 'report schema is exact ordered whitelist'

$dirty = New-GoodKeySelectionEvidence
$dirty['rawText'] = 'RAW_SECRET_SENTINEL'
$dirty['compositionText'] = 'SECRET_PREEDIT_SENTINEL'
$dirty['selectionText'] = 'SECRET_SELECTION_SENTINEL'
$dirty['selectionHash'] = 'HASH_SENTINEL_0123456789'
$dirty['path'] = 'C:\SECRET_PATH_SENTINEL'
$dirty['exceptionMessage'] = 'SECRET_EXCEPTION_SENTINEL'
$dirty['preferredLanguage'] = 'C:\evil\path.txt'
$cleanReport = New-NativeImeReport -Evidence $dirty
$cleanJson = $cleanReport | ConvertTo-Json -Depth 4
Assert-Contract ($cleanJson -notmatch 'SENTINEL' -and $cleanJson -notmatch 'evil' -and $cleanReport.preferredLanguage -eq 'auto') 'whitelist strips injected strings hashes paths and raw text'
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
    @{ name = 'closed IME rejected'; patch = @{ imeOpen = $false } },
    @{ name = 'focus not on own probe rejected'; patch = @{ focusReady = $false } },
    @{ name = 'ime context missing rejected'; patch = @{ imeContext = $false } },
    @{ name = 'zero layout inventory with claimed evidence rejected'; patch = @{ layoutCount = 0; eastAsianLayoutCount = 0 } },
    @{ name = 'restore failure cannot pass'; patch = @{ restored = $false } },
    @{ name = 'imm candidate without enumerated list flag rejected'; patch = @{ immCandidateEnumerated = $false } },
    @{ name = 'unknown candidate source rejected'; patch = @{ candidateSource = 'guessed' } },
    @{ name = 'missing candidate source on legacy evidence rejected safely'; patch = @{ candidateSource = $null } }
)
foreach ($item in $counterexamples) {
    $evidence = New-GoodEvidence
    foreach ($key in $item.patch.Keys) { $evidence[$key] = $item.patch[$key] }
    $report = New-NativeImeReport -Evidence $evidence
    Assert-Contract ($report.status -ne 'pass') $item.name
    Assert-Contract ($report.status -in @('unavailable', 'unverified')) "non-pass status domain for $($item.name)"
}

$keyCounterexamples = @(
    @{ name = 'single non-ascii commit is not candidate pass'; patch = @{ candidate = $false; selectionAttemptCount = 1; selectionCommitCount = 1; physicalCommitObserved = $true; selectionPreeditVerified = $false; selectionRepeatStable = $false; selectionDistinct = $false } },
    @{ name = 'non-ascii kana-like result with failed distinctness rejected'; patch = @{ committed = $true; committedNonAscii = $true; selectionDistinct = $false } },
    @{ name = 'identical outputs for key 1 and key 2 rejected'; patch = @{ selectionDistinct = $false } },
    @{ name = 'unstable repeat for same digit rejected'; patch = @{ selectionRepeatStable = $false } },
    @{ name = 'partial four round run rejected'; patch = @{ selectionAttemptCount = 2; selectionCommitCount = 2; selectionRepeatStable = $false; selectionDistinct = $true } },
    @{ name = 'one round non-han or ascii residue rejected via commit count'; patch = @{ selectionCommitCount = 3 } },
    @{ name = 'preedit not verified on every round rejected'; patch = @{ selectionPreeditVerified = $false } },
    @{ name = 'physical commit not observed rejected'; patch = @{ physicalCommitObserved = $false } },
    @{ name = 'physical selection cannot also claim IMM enumeration'; patch = @{ immCandidateEnumerated = $true } },
    @{ name = 'physical selection must not fabricate imm candidate list count'; patch = @{ candidateCount = 4; immCandidateEnumerated = $true } },
    @{ name = 'physical selection still requires physical keys only'; patch = @{ physicalKeysOnly = $false } },
    @{ name = 'physical selection source mismatch with imm flag rejected'; patch = @{ candidateSource = 'imm'; candidateCount = 0 } }
)
foreach ($item in $keyCounterexamples) {
    $evidence = New-GoodKeySelectionEvidence
    foreach ($key in $item.patch.Keys) { $evidence[$key] = $item.patch[$key] }
    $report = New-NativeImeReport -Evidence $evidence
    Assert-Contract ($report.status -in @('unverified', 'unavailable')) "$($item.name) keeps unverified/unavailable status"
    Assert-Contract (-not $report.candidate -and $report.candidateSource -eq 'none') "$($item.name) does not claim verified candidate source"
}

$keyNoRestore = New-GoodKeySelectionEvidence
$keyNoRestore['restored'] = $false
$keyNoRestoreReport = New-NativeImeReport -Evidence $keyNoRestore
Assert-Contract ($keyNoRestoreReport.status -eq 'unverified' -and $keyNoRestoreReport.stage -eq 'restore' -and $keyNoRestoreReport.candidate) 'physical selection still requires restored layout to pass'

$partialCommit = New-GoodKeySelectionEvidence
$partialCommit['candidate'] = $false
$partialCommit['candidateSource'] = 'none'
$partialCommit['selectionAttemptCount'] = 2
$partialCommit['selectionCommitCount'] = 1
$partialCommit['selectionRepeatStable'] = $false
$partialCommit['selectionDistinct'] = $false
$partialReport = New-NativeImeReport -Evidence $partialCommit
Assert-Contract ($partialReport.status -eq 'unverified' -and $partialReport.stage -eq 'candidate') 'insufficient key evidence is unverified at candidate stage'
Assert-Contract ($partialReport.physicalCommitObserved -and $partialReport.selectionCommitCount -eq 1) 'partial report still records whether physical commit occurred'

$legacyWithoutSource = New-GoodEvidence
$legacyWithoutSource.Remove('candidateSource')
$legacyReport = New-NativeImeReport -Evidence $legacyWithoutSource
Assert-Contract ($legacyReport.status -eq 'unverified' -and -not $legacyReport.candidate -and $legacyReport.candidateSource -eq 'none') 'missing candidateSource never silently passes'

$noEngine = New-GoodEvidence
foreach ($key in @('composition', 'candidate', 'committed', 'switched', 'compositionLength', 'candidateCount')) {
    $noEngine[$key] = $(if ($key -like '*Length' -or $key -like '*Count') { 0 } else { $false })
}
$noEngine['immCandidateEnumerated'] = $false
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
    candidate = $true; candidateCount = 3; candidateSource = 'imm'; immCandidateEnumerated = $true
    committed = $true; committedNonAscii = $true
    restored = $false; physicalKeysOnly = $true; elapsedMs = 900
})).reasonCode
Assert-Contract ($noRestoreReason -eq 'original-layout-restore-unverified') 'restore failure has explicit reason code'

Write-Host "PASS native IME pure contract ($script:passed assertions)."
