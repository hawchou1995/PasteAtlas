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
# Prefer the actual accessible install action; static heading exposure can vary.
$nav=[Diagnostics.Stopwatch]::StartNew()
do{
    $install=Find-Named $root 'Install ZIP pack' $true
    if($install -and $install.Current.IsEnabled){break}
    if(!$install){Invoke-Button $root 'Plugins'}
    Start-Sleep -Milliseconds 1000
}while($nav.Elapsed.TotalSeconds -lt 45)
if(!$install -or !$install.Current.IsEnabled){
    $root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)|Where-Object {$_.Current.Name -match 'OCR|Plugins|Install|Not installed'}|ForEach-Object{Write-Host ('Preference UIA '+$_.Current.ControlType.ProgrammaticName+' '+$_.Current.Name+' enabled='+$_.Current.IsEnabled)}
    throw 'Install ZIP pack action unavailable after tab navigation'
}
[void](Wait-For {Find-Named $root 'Not installed'} 'Not installed status')
Invoke-Button $root 'Install ZIP pack'
$dialog=Wait-For {Find-FileDialog} 'native Open file picker'
# Native file dialogs can initially expose an empty automation subtree. Poll for
# the specific file-name combo/edit (never choose a generic search box).
function Find-FileNameValue {
    $elements=$dialog.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)
    $matches=@()
    foreach($el in $elements){
        $id=$el.Current.AutomationId
        $name=$el.Current.Name
        $type=$el.Current.ControlType
        if($type -ne [Windows.Automation.ControlType]::Edit -and $type -ne [Windows.Automation.ControlType]::ComboBox){continue}
        $candidate=($id -eq '1001' -or $id -eq '1148' -or $name -match '^File name')
        if(!$candidate){
            $parent=[Windows.Automation.TreeWalker]::RawViewWalker.GetParent($el)
            $candidate=$parent -and ($parent.Current.AutomationId -eq '1148' -or $parent.Current.Name -match '^File name')
        }
        if(!$candidate){continue}
        $pattern=$null
        if($el.TryGetCurrentPattern([Windows.Automation.ValuePattern]::Pattern,[ref]$pattern) -and !$pattern.Current.IsReadOnly){
            $matches+=@(@{element=$el;value=$pattern;type=$type;id=$id})
        }
    }
    $exact=@($matches|Where-Object {$_.type -eq [Windows.Automation.ControlType]::Edit})
    if($exact.Count -eq 1){return $exact[0]}
    if($matches.Count -eq 1){return $matches[0]}
}
$fileName=$null
try{$fileName=Wait-For {Find-FileNameValue} 'native File name input' 8}catch{}
if($fileName){
    $fileName.value.SetValue((Resolve-Path -LiteralPath $PackPath).Path)
    Invoke-Button $dialog 'Open'
}else{
    # Some Windows Common Item Dialog providers omit the bottom controls from
    # UIA. Use the File name accelerator only while the exact known modal is
    # the verified foreground window on the disposable guest.
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class PaddleDialogFocus {
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr hwnd);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
'@
    $target=[IntPtr]$dialog.Current.NativeWindowHandle
    if($target -eq [IntPtr]::Zero -or $dialog.Current.ProcessId -ne $AppProcessId){throw 'Unexpected dialog identity'}
    [void][PaddleDialogFocus]::SetForegroundWindow($target)
    Start-Sleep -Milliseconds 350
    function Require-ModalForeground {
        if([PaddleDialogFocus]::GetForegroundWindow() -ne $target){throw 'File picker lost verified foreground; no input sent'}
    }
    Require-ModalForeground
    [Windows.Forms.SendKeys]::SendWait('%n')
    Start-Sleep -Milliseconds 250
    Require-ModalForeground
    [Windows.Forms.SendKeys]::SendWait('^a')
    $path=(Resolve-Path -LiteralPath $PackPath).Path
    if($path -match '[+^%~(){}\[\]]'){throw 'Unexpected special characters in CI fixture path'}
    Require-ModalForeground
    [Windows.Forms.SendKeys]::SendWait($path)
    Require-ModalForeground
    [Windows.Forms.SendKeys]::SendWait('{ENTER}')
}
[void](Wait-For {Find-Named $root 'Verified Small'} 'Verified Small status' 60)
$worker=Join-Path $env:LOCALAPPDATA 'app.pasteatlas.desktop\prod\plugins\official-paddle-ocr\small\paste3000-ocr-paddle.exe'
if(!(Test-Path -LiteralPath $worker -PathType Leaf) -or (Get-FileHash -LiteralPath $worker -Algorithm SHA256).Hash.ToLowerInvariant() -ne 'f8625ed1c2c535c1260eeabb49eedc1a581fe9ad93ae20c861c5361622829ca0'){throw 'Installed worker not matched'}
Invoke-Button $root 'Uninstall pack'
Invoke-Button $root 'OK'
[void](Wait-For {Find-Named $root 'Not installed'} 'Not installed after removal' 60)
if(Test-Path -LiteralPath $worker){throw 'Worker remained after physical uninstall'}
Write-Host 'PASS: actual Preferences Plugins navigation, native ZIP file picker, verified installed status, confirmed uninstall, UI status and physical removal.'
