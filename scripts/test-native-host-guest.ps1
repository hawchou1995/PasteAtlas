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
    $ready=$raw['readyMs']
    if(($ready -isnot [double] -and $ready -isnot [long] -and $ready -isnot [int]) -or ![double]::IsFinite($ready) -or $ready -lt 0 -or $ready -gt 120000){throw 'Bad ready duration'}
    $out['readyMs']=$ready
    if(($raw['loopStarts'] -isnot [long] -and $raw['loopStarts'] -isnot [int]) -or $raw['loopStarts'] -ne 1){throw 'Expected one resident loop'}
    $out['loopStarts']=$raw['loopStarts']
    $counts=@{unicode=15;callbacks=31;cancelled=1;suppressed=30;rows=10002;uses=3}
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
function Get-RichStage([bool]$Alive,[bool]$Owner,[bool]$Sequence,[bool]$Foreground,[bool]$Focused){
    if(!$Alive){return 'rtf-alive'}
    if(!$Owner){return 'rtf-owner'}
    if(!$Sequence){return 'rtf-sequence'}
    if(!$Foreground){return 'rtf-foreground'}
    if(!$Focused){return 'rtf-focused'}
    return 'rtf-paste'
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
        $last=@($err.Result.Split([char]10) | ForEach-Object {$_.Trim()} | Where-Object {$_ -cmatch '^HOST_STAGE (editor|capture|callback|selection|recopy|cancellation)$'})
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
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern IntPtr GetFocus();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr form);
    [DllImport("user32.dll")] static extern IntPtr SetFocus(IntPtr edit);
    [DllImport("user32.dll")] static extern IntPtr GetClipboardOwner();
    [DllImport("user32.dll")] public static extern uint GetClipboardSequenceNumber();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    public static bool OwnedBy(uint publisher) {
        uint owner;
        return GetWindowThreadProcessId(GetClipboardOwner(),out owner)!=0 && owner==publisher;
    }
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool BringWindowToTop(IntPtr form);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    public static void Activate(IntPtr form, IntPtr editor) {
        uint current = GetCurrentThreadId();
        if (GetWindowThreadProcessId(form, out _) != current ||
            GetWindowThreadProcessId(editor, out _) != current) return;
        IntPtr active = GetForegroundWindow();
        uint foreground = active == IntPtr.Zero ? 0 : GetWindowThreadProcessId(active, out _);
        bool attached = foreground != 0 && foreground != current && AttachThreadInput(current, foreground, true);
        try {
            BringWindowToTop(form);
            SetForegroundWindow(form);
            if (GetForegroundWindow() == form) SetFocus(editor);
        } finally {
            if (attached && !AttachThreadInput(current, foreground, false))
                throw new InvalidOperationException("RichEdit foreground release failed");
        }
    }
}
'@
    $form=[Windows.Forms.Form]::new()
    $form.Text='Paste3000 synthetic RTF'
    $form.TopMost=$true
    $box=[Windows.Forms.RichTextBox]::new()
    $box.Dock='Fill'; $form.Controls.Add($box)
    $form.Show(); $form.Activate(); [void]$box.Focus()
    [Windows.Forms.Application]::DoEvents()
    $p=Start-Guest '--guest-publish-rtf'
    $line=$p.StandardOutput.ReadLineAsync()
    if(!$line.Wait(10000) -or $line.Result -cnotmatch '^PUBLISH_READY ([1-9][0-9]{0,9})$'){throw 'Missing RTF stamp'}
    $seq=[uint32]$Matches[1]
    $stage='rtf-probe'
    $timer=[Diagnostics.Stopwatch]::StartNew()
    do {
        [Windows.Forms.Application]::DoEvents()
        $context=@{
            Alive = !$p.HasExited
            Owner = [RichProbe]::OwnedBy($p.Id)
            Sequence = $seq -ne 0 -and [RichProbe]::GetClipboardSequenceNumber() -eq $seq
            Foreground = [RichProbe]::GetForegroundWindow().ToInt64() -eq $form.Handle.ToInt64()
            Focused = [RichProbe]::GetFocus().ToInt64() -eq $box.Handle.ToInt64()
        }
        $stage=Get-RichStage @context
        if($stage -eq 'rtf-paste'){break}
        if($stage -notin 'rtf-foreground','rtf-focused'){throw 'Publisher changed'}
        [RichProbe]::Activate($form.Handle,$box.Handle)
        Start-Sleep -Milliseconds 20
    } while($timer.ElapsedMilliseconds -lt 3000)
    if($stage -ne 'rtf-paste'){throw 'Rich target never gained focus'}
    $box.Paste([Windows.Forms.DataFormats]::GetFormat([Windows.Forms.DataFormats]::Rtf))
    [Windows.Forms.Application]::DoEvents()
    $stage='rtf-readback'
    $box.Select(0,1)
    if(!(Test-RichResult $box.Text ($null -ne $box.SelectionFont -and $box.SelectionFont.Bold))){throw 'Rich text mismatch'}
    $p.StandardInput.WriteLine('DONE');$p.StandardInput.Flush()
    if(!$p.WaitForExit(10000) -or $p.ExitCode -ne 0){throw 'RTF publisher exit'}
    $result.rtfBold=$true
    $result|ConvertTo-Json -Depth 5|Set-Content -LiteralPath (Join-Path $dir 'resident.json') -Encoding utf8NoBOM
    'PASS 30 cross-process cycles, cancelled focus switch, copy after suppression, rich RTF paste'
} catch {
    @{stage=$stage}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $dir 'resident-failure.json') -Encoding utf8NoBOM
    throw "Resident acceptance failed at $stage"
} finally {
    if($form){$form.Dispose()}
    if($p){if(!$p.HasExited){$p.Kill($true);[void]$p.WaitForExit(5000)};$p.Dispose()}
}
