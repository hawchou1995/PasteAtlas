# No window, input or clipboard calls.
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'test-native-host-guest.ps1')
$good=@{wakeMs=@(1..30);pasteMs=@(1..30);unicode=15;callbacks=30;suppressed=30;rows=10002;uses=3;reopened=$true;recopy=$true;released=$true;crossProcess=$true;extra='omit'}
function Read-TestHost { Read-HostEvidence @('M2_HOST '+($good | ConvertTo-Json -Compress)) }
function Assert-Invalid {
    try { $null=Read-TestHost } catch {return}
    throw 'Invalid host evidence passed'
}
if(((Read-TestHost)|ConvertTo-Json) -match 'omit'){throw 'Unexpected field exported'}
foreach($k in 'released','recopy','crossProcess','reopened'){
    $good[$k]='true'; Assert-Invalid; $good[$k]=$true
}
foreach($k in 'unicode','callbacks','suppressed','rows','uses'){
    $good[$k]--; Assert-Invalid; $good[$k]++
}
$good.wakeMs=@(1..29);Assert-Invalid;$good.wakeMs=@(1..30)
$good.pasteMs[0]=-1;Assert-Invalid;$good.pasteMs[0]='1';Assert-Invalid
if(!(Test-RichResult 'Paste3000 RTF 中文' $true) -or (Test-RichResult 'Paste3000 RTF 中文' $false) -or (Test-RichResult 'Paste3000 RTF' $true)){throw 'RichEdit fidelity check failed'}
'PASS resident and RTF projection, 12 rejection cases and three render cases'
