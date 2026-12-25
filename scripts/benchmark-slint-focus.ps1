param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference='Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') { throw 'Disposable guest only.' }
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) { throw 'No interactive guest session.' }
Add-Type -AssemblyName System.Windows.Forms
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class LabForeground {
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
}
'@
$root=Join-Path $env:RUNNER_TEMP 'paste3000-controlled-focus'
New-Item -Force -ItemType Directory -Path $root | Out-Null
$log=Join-Path $root 'events.jsonl'
$err=Join-Path $root 'stderr.txt'
$form=New-Object Windows.Forms.Form
$form.Text='Paste3000 synthetic target editor'
$form.Width=500
$form.Height=200
$edit=New-Object Windows.Forms.TextBox
$edit.Multiline=$true
$edit.Dock='Fill'
$form.Controls.Add($edit)
$form.Show()
$form.Activate()
$edit.Focus() | Out-Null
$app=$null
$result=[ordered]@{status='not_collected';scope='One controlled synthetic editor in GitHub guest; real global shortcut and unicode clipboard paste; explicit window focus, not IME composition.'}
function Pump([int]$milliseconds) {
 $sw=[Diagnostics.Stopwatch]::StartNew()
 while($sw.ElapsedMilliseconds -lt $milliseconds) {
  [Windows.Forms.Application]::DoEvents()
  Start-Sleep -Milliseconds 15
 }
}
function Events {
 if(Test-Path -LiteralPath $log) { foreach($line in Get-Content -LiteralPath $log) { try { $line | ConvertFrom-Json } catch {} } }
}
try {
 $app=Start-Process -FilePath (Resolve-Path -LiteralPath $Exe).Path -ArgumentList @('--guest-focus',$form.Handle.ToInt64(),$PID) -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError $err
 $sw=[Diagnostics.Stopwatch]::StartNew()
 do { Pump 100; $events=@(Events); $app.Refresh() } while(!($events.event -contains 'focus_ready') -and !$app.HasExited -and $sw.Elapsed.TotalSeconds -lt 20)
 if(!($events.event -contains 'focus_ready')) { throw 'Native hotkey fixture did not initialize.' }
 $form.Activate()
 $edit.Focus()|Out-Null
 Pump 300
 if([LabForeground]::GetForegroundWindow() -ne $form.Handle) { throw 'OS did not grant foreground to the synthetic test editor.' }
 $send=[Diagnostics.Stopwatch]::StartNew()
 [Windows.Forms.SendKeys]::SendWait('^+{F12}')
 do { Pump 100; $events=@(Events); $app.Refresh() } while(!$app.HasExited -and $send.Elapsed.TotalSeconds -lt 30)
 if(!$app.HasExited) { throw 'Native focus test timed out.' }
 $events=@(Events)
 $result.events=$events
 $expected='Fixture 09999 / '+[char]0x526A+[char]0x8D34+[char]0x677F+' / test row'
 $result.syntheticPasteExact=($edit.Text -ceq $expected)
 $open=$events|Where-Object event -eq 'hotkey_open'|Select-Object -First 1
 $restore=$events|Where-Object event -eq 'edit_focus_restore'|Select-Object -First 1
 $result.hotkeyPreservedTarget=($open.targetPreserved -eq $true)
 $result.explicitActivation=($restore.explicitActivation -eq $true)
 $result.targetRestored=($restore.targetRestored -eq $true)
 $result.exitCode=$app.ExitCode
 $result.status='collected'
 if($app.ExitCode -or !$result.syntheticPasteExact -or !$result.hotkeyPreservedTarget) { throw 'Exact controlled hotkey/paste test failed.' }
} finally {
 $result | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath focus-lab.json -Encoding utf8
 Get-Content -LiteralPath focus-lab.json
 if($app){$app.Refresh();if(!$app.HasExited){Stop-Process -Id $app.Id -Force; $app.WaitForExit()}}
 $form.Close()
 $form.Dispose()
 if(Test-Path -LiteralPath $err){Get-Content -LiteralPath $err}
}
