param([Parameter(Mandatory=$true)][long]$WindowHandle,[Parameter(Mandatory=$true)][int]$AppProcessId,[Parameter(Mandatory=$true)][string]$PackPath)
$ErrorActionPreference='Stop'
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows'){throw 'UI smoke is restricted to hosted Windows guests'}
if(![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0){throw 'Interactive guest required'}
if((Get-FileHash -LiteralPath $PackPath -Algorithm SHA256).Hash.ToLowerInvariant() -ne '1ac1fcf6759fceac02d173b3cf72a582df3c90d4cd065db95a1c069e3767308d'){throw 'Wrong pack SHA256'}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
$root=[Windows.Automation.AutomationElement]::FromHandle([IntPtr]$WindowHandle)
if(!$root -or $root.Current.ProcessId -ne $AppProcessId){throw 'Unexpected preference window'}
function Find-Named($scope,[string]$name,[bool]$button=$false){
    $nameCondition=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$name)
    if($button){
        $buttonCondition=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Button)
        $condition=[Windows.Automation.AndCondition]::new($nameCondition,$buttonCondition)
    }else{$condition=$nameCondition}
    $scope.FindFirst([Windows.Automation.TreeScope]::Descendants,$condition)
}
function Wait-For([scriptblock]$f,[string]$expected,[int]$seconds=45){
    $sw=[Diagnostics.Stopwatch]::StartNew()
    do{
        try{$found=&$f;if($found){return $found}}catch [Windows.Automation.ElementNotAvailableException]{}
        Start-Sleep -Milliseconds 300
    }while($sw.Elapsed.TotalSeconds -lt $seconds)
    throw "UI item not found: $expected"
}
function Invoke-Button($scope,[string]$name){
    $el=Wait-For {Find-Named $scope $name $true} $name
    if(!$el.Current.IsEnabled){throw "Button disabled: $name"}
    $invoke=$el.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern)
    $invoke.Invoke()
}
function Find-FileDialog {
    $pidCond=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ProcessIdProperty,$AppProcessId)
    $tops=[Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children,$pidCond)
    $matches=@($tops|Where-Object {$_.Current.NativeWindowHandle -ne $WindowHandle -and ($_.Current.Name -eq 'Open' -or $_.Current.ClassName -eq '#32770')})
    if($matches.Count -gt 1){throw 'Unexpected multiple native dialogs'}
    if($matches.Count -eq 1){return $matches[0]}
}
Invoke-Button $root 'Plugins'
[void](Wait-For {Find-Named $root 'PP-OCRv6 · Official local model'} 'PP-OCRv6 plugin heading')
[void](Wait-For {Find-Named $root 'Not installed'} 'Not installed status')
Invoke-Button $root 'Install ZIP pack'
$dialog=Wait-For {Find-FileDialog} 'native Open file picker'
$editCond=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty,[Windows.Automation.ControlType]::Edit)
$edits=$dialog.FindAll([Windows.Automation.TreeScope]::Descendants,$editCond)
$candidates=@($edits|Where-Object {$_.Current.AutomationId -eq '1001' -or $_.Current.Name -match '^File name'})
if($candidates.Count -eq 0 -and $edits.Count -eq 1){$candidates=@($edits[0])}
if($candidates.Count -ne 1){throw 'Exact File name input not found'}
$value=$candidates[0].GetCurrentPattern([Windows.Automation.ValuePattern]::Pattern)
$value.SetValue((Resolve-Path -LiteralPath $PackPath).Path)
Invoke-Button $dialog 'Open'
[void](Wait-For {Find-Named $root 'Verified Small'} 'Verified Small status' 60)
$worker=Join-Path $env:LOCALAPPDATA 'app.pasteatlas.desktop\prod\plugins\official-paddle-ocr\small\paste3000-ocr-paddle.exe'
if(!(Test-Path -LiteralPath $worker -PathType Leaf) -or (Get-FileHash -LiteralPath $worker -Algorithm SHA256).Hash.ToLowerInvariant() -ne 'f8625ed1c2c535c1260eeabb49eedc1a581fe9ad93ae20c861c5361622829ca0'){throw 'Installed worker not matched'}
Invoke-Button $root 'Uninstall pack'
Invoke-Button $root 'OK'
[void](Wait-For {Find-Named $root 'Not installed'} 'Not installed after removal' 60)
if(Test-Path -LiteralPath $worker){throw 'Worker remained after physical uninstall'}
Write-Host 'PASS: actual Preferences Plugins navigation, native ZIP file picker, verified installed status, confirmed uninstall, UI status and physical removal.'
