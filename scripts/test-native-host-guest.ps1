param([string]$Exe)
$ErrorActionPreference='Stop'
function Read-HostEvidence([string[]]$Lines) {
    if($Lines.Count -ne 1 -or !$Lines[0].StartsWith('M2_HOST ')){throw 'Missing single resident contract'}
    $raw=$Lines[0].Substring(8)|ConvertFrom-Json -AsHashtable
    $out=[ordered]@{}
    foreach($key in 'wakeMs','pasteMs'){
        $values=$raw[$key]
        if($values -isnot [array] -or $values.Count -ne 30){throw 'Expected 30 cycles'}
        foreach($value in $values){
            if(($value -isnot [double] -and $value -isnot [long] -and $value -isnot [int]) -or ![double]::IsFinite($value) -or $value -lt 0 -or $value -gt 120000){throw 'Bad duration'}
        }
        $out[$key]=$values
    }
    $counts=@{unicode=15;callbacks=30;suppressed=30;rows=10002;uses=3}
    foreach($key in $counts.Keys){
        if(($raw[$key] -isnot [long] -and $raw[$key] -isnot [int]) -or $raw[$key] -ne $counts[$key]){throw 'Bad resident count'}
        $out[$key]=$raw[$key]
    }
    foreach($key in 'reopened','recopy','released','crossProcess'){
        if($raw[$key] -isnot [bool] -or !$raw[$key]){throw 'Resident gate failed'}
        $out[$key]=$true
    }
    return $out
}
function Test-RichResult([string]$Value,[bool]$Bold){
    return $Bold -and $Value.TrimEnd([char]13,[char]10) -ceq 'Paste3000 RTF 中文'
}
if ($MyInvocation.InvocationName -eq '.') { return }
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows' -or
    ![IO.Path]::IsPathFullyQualified($env:RUNNER_TEMP) -or ![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0 -or
    [Threading.Thread]::CurrentThread.GetApartmentState() -ne 'STA'){throw 'Disposable interactive STA guest required'}
$dir=Join-Path $env:RUNNER_TEMP 'paste3000-native-host-report'
[void][IO.Directory]::CreateDirectory($dir)
$exePath=(Resolve-Path -LiteralPath $Exe).Path
function Start-Guest([string]$Mode) {
    $info=[Diagnostics.ProcessStartInfo]::new($exePath,$Mode)
    $info.UseShellExecute=$false
    $info.RedirectStandardInput=$true
    $info.RedirectStandardOutput=$true
    $info.RedirectStandardError=$true
    $info.CreateNoWindow=$true
    return [Diagnostics.Process]::Start($info)
}
$p=$null; $form=$null; $stage='launch'
try {
    $p=Start-Guest '--guest-resident'
    $out=$p.StandardOutput.ReadToEndAsync(); $err=$p.StandardError.ReadToEndAsync()
    if(!$p.WaitForExit(150000)){throw 'Resident deadline'}
    if($p.ExitCode -ne 0){
        $last=@($err.Result.Split([char]10) | ForEach-Object {$_.Trim()} | Where-Object {$_ -cmatch '^HOST_STAGE (editor|capture|callback|selection|recopy)$'})
        if($last.Count){$stage=$last[-1].Substring(11)}
        throw 'Resident rejected'
    }
    $stage='contract'
    $result=Read-HostEvidence @($out.Result.Trim().Split([char]10))
    $p.Dispose(); $p=$null
    $stage='rtf-launch'
    Add-Type -AssemblyName System.Windows.Forms
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class RichProbe {
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern IntPtr GetFocus();
    [DllImport("user32.dll")] static extern IntPtr GetClipboardOwner();
    [DllImport("user32.dll")] static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    public static bool Ready(IntPtr form,IntPtr edit,uint publisher,uint sequence){
        uint owner;
        return GetForegroundWindow()==form && GetFocus()==edit && GetWindowThreadProcessId(GetClipboardOwner(),out owner)!=0 && owner==publisher && sequence!=0 && GetClipboardSequenceNumber()==sequence;
    }
}
'@
    $form=[Windows.Forms.Form]::new()
    $form.Text='Paste3000 synthetic RTF'
    $box=[Windows.Forms.RichTextBox]::new()
    $box.Dock='Fill'; $form.Controls.Add($box)
    $form.Show(); $form.Activate(); [void]$box.Focus()
    [Windows.Forms.Application]::DoEvents()
    $p=Start-Guest '--guest-publish-rtf'
    $line=$p.StandardOutput.ReadLineAsync()
    if(!$line.Wait(10000) -or $line.Result -cnotmatch '^PUBLISH_READY ([1-9][0-9]{0,9})$'){throw 'Missing RTF stamp'}
    $seq=[uint32]$Matches[1]
    $stage='rtf-paste'
    $form.Activate(); [void]$box.Focus(); [Windows.Forms.Application]::DoEvents()
    if($p.HasExited -or ![RichProbe]::Ready($form.Handle,$box.Handle,$p.Id,$seq)){throw 'RTF context mismatch'}
    $box.Paste()
    [Windows.Forms.Application]::DoEvents()
    $stage='rtf-readback'
    $box.Select(0,1)
    if(!(Test-RichResult $box.Text ($null -ne $box.SelectionFont -and $box.SelectionFont.Bold))){throw 'Rich text mismatch'}
    $p.StandardInput.WriteLine('DONE');$p.StandardInput.Flush()
    if(!$p.WaitForExit(10000) -or $p.ExitCode -ne 0){throw 'RTF publisher exit'}
    $result.rtfBold=$true
    $result|ConvertTo-Json -Depth 5|Set-Content -LiteralPath (Join-Path $dir 'resident.json') -Encoding utf8NoBOM
    'PASS 30 cross-process cycles, copy after suppression, rich RTF paste'
} catch {
    @{stage=$stage}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $dir 'resident-failure.json') -Encoding utf8NoBOM
    throw "Resident acceptance failed at $stage"
} finally {
    if($form){$form.Dispose()}
    if($p){if(!$p.HasExited){$p.Kill($true);[void]$p.WaitForExit(5000)};$p.Dispose()}
}
