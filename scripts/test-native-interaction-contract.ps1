# Pure protocol tests. No desktop or clipboard access.
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'native-interaction-contract.ps1')
$starts=@(foreach($i in 0..14) {
    'M2_EXISTING '+(@{round=$i%3;readyMs=11;firstFrameMs=20;extra='not-exported'} | ConvertTo-Json -Compress)
})
$sample=@{wakeMs=@(1..30);pasteMs=@(1..30);unicode=15;imeContext=$false;extra='not-exported'
    compositionBlocked=$true;staleBlocked=$true;focusBlocked=$true;hotkeyReleased=$true
    noRecapture=$true;html=$true;rtf=$true;dib=$true;hdrop=$true;fallbacks=2}
function New-Transcript {
    $starts
    'M2_INTERACTION '+($sample|ConvertTo-Json -Depth 5 -Compress)
    'M2_EDITOR_READY'
    'M2_INTERACTION_PASS'
}
function Assert-Refused([string[]]$Lines){
    try { $null=Read-Interaction $Lines } catch { return }
    throw 'Interaction accepted invalid evidence'
}
$lines=@(New-Transcript)
$result=Read-Interaction $lines
if($result.existing.Count -ne 15 -or $result.wakeMs.Count -ne 30 -or $result.imeContext -ne $false -or
    ($result|ConvertTo-Json -Depth 8) -match 'not-exported'){throw 'Invalid evidence projection'}
Assert-Refused $lines[1..17]
Assert-Refused $lines[0..16]
Assert-Refused ($lines+@('M2_INTERACTION_PASS'))
$sample.html=$false;Assert-Refused @(New-Transcript);$sample.html=$true
$sample.staleBlocked='true';Assert-Refused @(New-Transcript);$sample.staleBlocked=$true
$sample.pasteMs=@(1..29);Assert-Refused @(New-Transcript);$sample.pasteMs=@(1..30)
$sample.wakeMs[2]=-1;Assert-Refused @(New-Transcript);$sample.wakeMs[2]=3
$sample.wakeMs[2]='not-exported';Assert-Refused @(New-Transcript);$sample.wakeMs[2]=3
$starts[1]=$starts[0];Assert-Refused @(New-Transcript)
'PASS interaction evidence projection and nine rejection cases'
