# No window, input or clipboard calls.
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'test-native-host-guest.ps1')
$good=@{wakeMs=@(1..30);pasteMs=@(1..30);loopStarts=1;readyMs=12.5;unicode=15;callbacks=31;cancelled=1;suppressed=30;rows=10002;uses=3;reopened=$true;recopy=$true;released=$true;crossProcess=$true;extra='omit'}
$script:rejections=0
function Read-TestHost { Read-HostEvidence @('M2_HOST '+($good | ConvertTo-Json -Compress)) }
function Assert-Invalid {
    try { $null=Read-TestHost } catch {$script:rejections++;return}
    throw 'Invalid host evidence passed'
}
foreach($v in 0,2,31,'1',$true,1.5,$null){$good.loopStarts=$v;Assert-Invalid}
$good.loopStarts=1
$null=$good.Remove('loopStarts');Assert-Invalid;$good.loopStarts=1
foreach($v in -1,120001,'12.5',$true,$false,$null,[double]::NaN,[double]::PositiveInfinity,[double]::NegativeInfinity){$good.readyMs=$v;Assert-Invalid}
$good.readyMs=12.5
$null=$good.Remove('readyMs');Assert-Invalid;$good.readyMs=12.5
$projected=Read-TestHost
if(!$projected.Contains('loopStarts') -or !$projected.Contains('readyMs') -or $projected.loopStarts -ne 1 -or $projected.readyMs -isnot [double] -or $projected.readyMs -ne 12.5){throw 'Missing resident loop or ready measurement'}
$good.readyMs=0.125
if((Read-TestHost).readyMs -ne 0.125){throw 'Ready measurement precision lost'}
$good.readyMs=12.5
if(($projected|ConvertTo-Json) -match 'omit'){throw 'Unexpected field exported'}
foreach($k in 'released','recopy','crossProcess','reopened'){
    $good[$k]='true'; Assert-Invalid; $good[$k]=$true
}
foreach($k in 'unicode','callbacks','cancelled','suppressed','rows','uses'){
    $good[$k]--; Assert-Invalid; $good[$k]++
}
$good.wakeMs=@(1..29);Assert-Invalid;$good.wakeMs=@(1..30)
$good.pasteMs[0]=-1;Assert-Invalid;$good.pasteMs[0]='1';Assert-Invalid
$rust=Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\experiments\native-slint-readonly\src\capture\guest\interaction\resident.rs') -Raw
$production=$rust.Split('#[cfg(test)]')[0]
if([regex]::Matches($production,'slint::run_event_loop_until_quit\(\)').Count -ne 1 -or $production.Contains('first_draw(')){throw 'Resident host must use one continuous loop without predraw'}
if(!(Test-RichResult 'Paste3000 RTF 中文' $true) -or (Test-RichResult 'Paste3000 RTF 中文' $false) -or (Test-RichResult 'Paste3000 RTF' $true)){throw 'RichEdit fidelity check failed'}
$context=@{Alive=$true;Owner=$true;Sequence=$true;Foreground=$true;Focused=$true}
if((Get-RichStage @context) -cne 'rtf-paste'){throw 'Valid RTF context rejected'}
foreach($key in @('Alive','Owner','Sequence','Foreground','Focused')){
    $context[$key]=$false
    if((Get-RichStage @context) -cne ('rtf-'+$key.ToLowerInvariant())){throw "Invalid RTF guard for $key"}
    $context[$key]=$true
}
$context.Owner=$false; $context.Focused=$false
if((Get-RichStage @context) -cne 'rtf-owner'){throw 'A foreign owner must stop delivery before refocusing'}
# Compile the exact helper in memory. No P/Invoke calls or window creation here.
$probe=Get-Content -LiteralPath (Join-Path $PSScriptRoot 'test-native-host-guest.ps1') -Raw
$source=[regex]::Match($probe,"(?s)Add-Type -TypeDefinition @'\r?\n(.*?)\r?\n'@").Groups[1].Value
if(!$source){throw 'No RichEdit helper'}
Add-Type -TypeDefinition $source
if($source -notmatch '(?s)AttachThreadInput[(]current, foreground, true[)].*try.*BringWindowToTop[(]form[)].*finally.*AttachThreadInput[(]current, foreground, false[)]'){
    throw 'Missing bounded RichEdit foreground handoff'
}
if($probe -notmatch '(?s)RichProbe]::Activate.*while[(].*if[(][$]stage -ne ''rtf-paste''[)].*[$]box.Paste'){
    throw 'RichEdit delivery must require a fresh target check after activation'
}
'PASS resident loopStarts/readyMs projection, '+$script:rejections+' rejection cases, three render cases, seven target guards and bounded activation'
