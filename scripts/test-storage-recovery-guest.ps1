param(
    [Parameter(Mandatory=$true)][string]$BaselineDirectory,
    [Parameter(Mandatory=$true)][string]$CandidateDirectory
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') { throw 'Disposable GitHub-hosted Windows runner required.' }
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) { throw 'Interactive guest required for native error dialog.' }
$profile = Join-Path $env:LOCALAPPDATA 'app.pasteatlas.desktop'
$bootstrap = Join-Path $profile 'prod'
$pointer = Join-Path $bootstrap 'storage.json'
$scratch = Join-Path $env:RUNNER_TEMP ('paste3000-storage-' + [Guid]::NewGuid().ToString('N'))
$custom = Join-Path (Join-Path $scratch ('Custom ' + [char]0x6570 + [char]0x636e + ' space')) 'PasteAtlasData/prod'
$offline = Join-Path $scratch 'offline'
$backup = Join-Path $scratch 'backup'
New-Item -ItemType Directory -Path (Join-Path $custom 'config'),$bootstrap -Force | Out-Null
if (Test-Path -LiteralPath $pointer) { throw 'Expected clean manifest' }
if (@(Get-ChildItem -LiteralPath $profile -File -Recurse).Count) { throw 'Expected clean application profile' }
function Get-Install {
    @('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*') | ForEach-Object {
        Get-ItemProperty -Path $_ -ErrorAction SilentlyContinue
    } | Where-Object DisplayName -eq 'PasteAtlas'
}
function Run-Installer([string]$exe) {
    $p=Start-Process -FilePath $exe -ArgumentList '/S' -WindowStyle Hidden -PassThru
    if (!$p.WaitForExit(90000)) { Stop-Process -Id $p.Id -Force; throw 'Installer timeout.' }
    if ($p.ExitCode -ne 0) { throw "Installer exit $($p.ExitCode)" }
}
function Install-Artifact([string]$directory,[string]$version) {
    $installers=@(Get-ChildItem -LiteralPath $directory -File -Filter '*-setup.exe')
    if($installers.Count -ne 1){throw 'Expected one verified installer artifact'}
    Run-Installer $installers[0].FullName
    $entries=@(Get-Install)
    if ($entries.Count -ne 1 -or $entries[0].DisplayVersion -ne $version) { throw "Expected installed version $version" }
    $installDir=([string]$entries[0].InstallLocation).Trim().Trim('"')
    if ((![IO.Path]::IsPathFullyQualified($installDir) -or $installDir -notmatch '^[A-Za-z]:') -or $installDir.Contains('"')) { throw 'Invalid installer path' }
    return (Resolve-Path -LiteralPath (Join-Path $installDir 'PasteAtlas.exe')).Path
}
function Write-Pointer([string]$directory) {
    @{version=1;environment='prod';dataDir=$directory;updatedAt=[DateTime]::UtcNow.ToString('o')} | ConvertTo-Json | Set-Content -LiteralPath $pointer -Encoding utf8NoBOM
}
function Hash-File([string]$path){(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash}
function Log-Snapshot {
    $result=@{}
    Get-ChildItem -LiteralPath $profile -File -Filter '*.log' -Recurse -ErrorAction SilentlyContinue | Where-Object { $_.Name -notmatch '^\d+\.log$' } | ForEach-Object {
        try { $result[$_.FullName]=[string](Get-Content -LiteralPath $_.FullName -Raw -Encoding UTF8 -ErrorAction Stop) } catch {}
    }
    return $result
}
function New-Log($before){
    $now=Log-Snapshot
    $results=foreach($name in $now.Keys){
        $s=$now[$name]
        if ($before.ContainsKey($name) -and $s.StartsWith([string]$before[$name],[StringComparison]::Ordinal)) { $s.Substring(([string]$before[$name]).Length) }
        else { $s }
    }
    return ($results -join "`n")
}
function Wait-Until([scriptblock]$predicate,[string]$failure){
    $sw=[Diagnostics.Stopwatch]::StartNew()
    do { if (& $predicate) { return }; Start-Sleep -Milliseconds 200 } while($sw.Elapsed.TotalSeconds -lt 45)
    throw $failure
}
function Stop-Fixture($process){
    if($null -ne $process){$process.Refresh(); if(!$process.HasExited){Stop-Process -Id $process.Id -Force; $process.WaitForExit()}}
}
function Start-Ready([string]$exe,[switch]$Candidate){
    $before=Log-Snapshot
    $p=Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
    try {
        Wait-Until { $p.Refresh(); if($p.HasExited){throw "Application exited $($p.ExitCode)"}; (New-Log $before).Contains('clipboard watcher started') -and (!$Candidate -or (New-Log $before).Contains('application startup ready')) } 'App did not start clipboard watcher'
        return $p
    } catch { Stop-Fixture $p; throw }
}
function Snapshot([string]$action,[string]$directory,[string]$output){
    python "$PSScriptRoot/test-storage-recovery-fixture.py" $action $directory $output
    if($LASTEXITCODE){throw "Synthetic snapshot failed: $action"}
}
function Assert-EqualSnapshot([string]$first,[string]$second){
    if((Hash-File $first) -ne (Hash-File $second)){throw "History/settings/image snapshot mismatch: $second"}
}
function Assert-NoFallback([string]$hash){
    if((Hash-File $pointer) -ne $hash){throw 'Configured storage pointer was rewritten'}
    foreach($name in @('db','config','state','resources')){
        if(Test-Path -LiteralPath (Join-Path $bootstrap $name)){throw "Fallback profile directory was created: $name"}
    }
}
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class StorageDialogTest {
    private delegate bool EnumProc(IntPtr hwnd, IntPtr p);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr p);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll",CharSet=CharSet.Unicode)] private static extern int GetClassName(IntPtr hwnd, StringBuilder name, int max);
    [DllImport("user32.dll")] private static extern bool PostMessage(IntPtr hwnd, uint msg, IntPtr wParam, IntPtr lParam);
    public static IntPtr Find(uint pid, string titlePart) {
        IntPtr result=IntPtr.Zero;
        EnumWindows((hwnd, _) => {
            uint owner; GetWindowThreadProcessId(hwnd, out owner);
            if(owner!=pid || !IsWindowVisible(hwnd)) return true;
            var text=new StringBuilder(512); GetWindowText(hwnd,text,text.Capacity);
            if(!text.ToString().Contains(titlePart)) return true;
            result=hwnd; return false;
        }, IntPtr.Zero);
        return result;
    }
    public static string Inspect(uint pid) {
        var result=new StringBuilder();
        EnumWindows((hwnd,_)=>{
            uint owner; GetWindowThreadProcessId(hwnd,out owner);
            if(owner!=pid) return true;
            var text=new StringBuilder(512); var name=new StringBuilder(128);
            GetWindowText(hwnd,text,text.Capacity); GetClassName(hwnd,name,name.Capacity);
            result.AppendLine($"hwnd={hwnd} visible={IsWindowVisible(hwnd)} class={name} title={text}");
            return true;
        },IntPtr.Zero);
        return result.ToString();
    }
    [DllImport("kernel32.dll", SetLastError=true)] private static extern bool GetExitCodeProcess(IntPtr process, out uint code);
    public static string NativeExit(IntPtr handle) {
        uint code; return GetExitCodeProcess(handle,out code) ? code.ToString() : "unavailable ("+Marshal.GetLastWin32Error()+")";
    }
    public static bool Close(IntPtr hwnd) { return PostMessage(hwnd,0x0010,IntPtr.Zero,IntPtr.Zero); }
}
"@

if (@(Get-Install).Count -ne 0) { throw 'Expected clean installer state' }
$main=$null
$secondary=$null
try {
    Write-Pointer $custom
    @{version=1;environment='prod';createdAt=[DateTime]::UtcNow.ToString('o')} | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $custom '.pasteatlas-storage.json') -Encoding utf8NoBOM
    @{onboarding=@{completed=$true};appearance=@{language='en-US'};general=@{dockIcon=$false;autoStart=$false;runAsAdmin=$false};clipboard=@{capture=@{text=$false;html=$false;rtf=$false;image=$false;files=$false;imageOcr=$false}}} |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $custom 'config/settings.json') -Encoding utf8NoBOM
    $originalPointer=Hash-File $pointer
    $oldExe=Install-Artifact $BaselineDirectory '0.5.2'
    $main=Start-Ready $oldExe
    Stop-Fixture $main; $main=$null
    Assert-NoFallback $originalPointer
    $seed=Join-Path $scratch 'seed.json'
    Snapshot seed $custom $seed
    Copy-Item -LiteralPath $custom -Destination $backup -Recurse
    $backupSnapshot=Join-Path $scratch 'backup.json'
    Snapshot snapshot $backup $backupSnapshot
    Assert-EqualSnapshot $seed $backupSnapshot

    $version=(Get-Content -Raw -LiteralPath 'package.json' | ConvertFrom-Json).version
    $newExe=Install-Artifact $CandidateDirectory $version
    $main=Start-Ready $newExe -Candidate
    Stop-Fixture $main; $main=$null
    Assert-NoFallback $originalPointer
    $upgraded=Join-Path $scratch 'upgraded.json'
    Snapshot snapshot $custom $upgraded
    Assert-EqualSnapshot $seed $upgraded

    # Only move the verified synthetic directory within this explicitly named scratch root.
    $resolved=(Resolve-Path -LiteralPath $custom).Path
    $scratchResolved=(Resolve-Path -LiteralPath $scratch).Path
    if(!$resolved.StartsWith($scratchResolved + '\',[StringComparison]::OrdinalIgnoreCase)){throw 'Fixture escaped scratch'}
    Move-Item -LiteralPath $resolved -Destination $offline
    $before=Log-Snapshot
    $main=Start-Process -FilePath $newExe -WindowStyle Hidden -PassThru
    try {
        Wait-Until { $main.Refresh(); if($main.HasExited){throw "Missing-directory app unexpectedly exited $($main.ExitCode)"}; [StorageDialogTest]::Find($main.Id,'Storage unavailable') -ne [IntPtr]::Zero } 'Native startup error dialog not visible'
    } catch {
        Write-Host "Outage process windows (including hidden):`n$([StorageDialogTest]::Inspect($main.Id))"
        Write-Host "Outage app logs:`n$(New-Log $before)"
        throw
    }
    $secondary=Start-Process -FilePath $newExe -WindowStyle Hidden -PassThru
    if (!$secondary.WaitForExit(30000)){throw 'Blocked second instance did not exit'}
    if ([StorageDialogTest]::Find($main.Id,'Paste3000 Preference') -ne [IntPtr]::Zero){throw 'Opened preferences during failed startup'}
    $newLog=New-Log $before
    if($newLog.Contains('clipboard watcher started') -or $newLog.Contains('sqlite pool ready') -or $newLog.Contains('settings store ready')){throw 'Storage-dependent services initialized during failed startup'}
    Assert-NoFallback $originalPointer
    if (Test-Path -LiteralPath $custom){throw 'Unavailable root was recreated'}
    $exitHandle=$main.Handle
    $dialog=[StorageDialogTest]::Find($main.Id,'Storage unavailable')
    if($dialog -eq [IntPtr]::Zero -or ![StorageDialogTest]::Close($dialog)){throw 'Failed to close exact native error dialog'}
    # Capture the original process's handle before waiting, and record both .NET
    # and Win32 status. Do not weaken the exact exit-code assertion.
    $exited=$main.WaitForExit(30000)
    $nativeCode=[StorageDialogTest]::NativeExit($exitHandle)
    $main.Refresh()
    $managedCode=if($exited){$main.ExitCode}else{'still running'}
    Write-Host "Outage dismissal: waited=$exited; managedExit=$managedCode; nativeExit=$nativeCode; pid=$($main.Id)"
    if(!$exited -or $managedCode -ne 1 -or $nativeCode -ne '1'){
        Write-Host "Outage app logs after dismissal:`n$(New-Log $before)"
        throw 'Error dialog did not terminate app with failure exit'
    }
    $main=$null
    Assert-NoFallback $originalPointer
    $offlineSnapshot=Join-Path $scratch 'offline.json'
    Snapshot snapshot $offline $offlineSnapshot
    Assert-EqualSnapshot $seed $offlineSnapshot
    if(!(Resolve-Path -LiteralPath $offline).Path.StartsWith($scratchResolved + '\',[StringComparison]::OrdinalIgnoreCase)){throw 'Offline root escaped scratch'}
    Move-Item -LiteralPath $offline -Destination $custom

    $main=Start-Ready $newExe -Candidate
    Stop-Fixture $main; $main=$null
    Assert-NoFallback $originalPointer
    $recovered=Join-Path $scratch 'recovered.json'
    Snapshot snapshot $custom $recovered
    Assert-EqualSnapshot $seed $recovered

    # Rollback is deliberately performed on the separate closed baseline backup.
    # Changing this guest pointer is an explicit fixture action, not candidate behavior.
    # NSIS copies its uninstaller to a temporary process so the original can
    # delete itself. WaitForExit on the initial process is not an uninstall
    # completion barrier; Start-Process -Wait waits the whole process tree.
    # The disposable guest job retains its 15-minute hard timeout.
    $uninstaller=Join-Path (Split-Path -Parent $newExe) 'uninstall.exe'
    $uninstallTimer=[Diagnostics.Stopwatch]::StartNew()
    $uninstallProcess=Start-Process -FilePath $uninstaller -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    $uninstallEntries=@(Get-Install).Count
    $uninstallBinaryPresent=Test-Path -LiteralPath $newExe -PathType Leaf
    Write-Host "Candidate uninstall tree finished: elapsedMs=$($uninstallTimer.ElapsedMilliseconds); parentExit=$($uninstallProcess.ExitCode); entries=$uninstallEntries; binaryPresent=$uninstallBinaryPresent"
    if($uninstallProcess.ExitCode -ne 0 -or $uninstallEntries -ne 0 -or $uninstallBinaryPresent) { throw 'Candidate uninstall left an app entry or binary before rollback' }
    New-Item -ItemType Directory -Path $bootstrap -Force | Out-Null
    Write-Pointer $backup
    $rollbackPointer=Hash-File $pointer
    $oldExe=Install-Artifact $BaselineDirectory '0.5.2'
    $main=Start-Ready $oldExe
    Stop-Fixture $main; $main=$null
    Assert-NoFallback $rollbackPointer
    $rolledBack=Join-Path $scratch 'rollback.json'
    Snapshot snapshot $backup $rolledBack
    Assert-EqualSnapshot $seed $rolledBack

    New-Item -ItemType Directory -Path 'storage-recovery-report' -Force | Out-Null
    @{oldVersion='0.5.2';candidateVersion=$version;passed=$true;syntheticOnly=$true;items=2;pinFavoriteRetained=$true;settingsRetained=$true;imageBytesRetained=$true;pointerUnchangedOnUpgradeAndOutage=$true;noFallbackProfile=$true;nativeErrorDialog=$true;noPartialStartup=$true;restoredRootRecovered=$true;baselineRollbackBackupVerified=$true} |
        ConvertTo-Json | Set-Content -LiteralPath 'storage-recovery-report/report.json' -Encoding utf8NoBOM
    foreach($report in @($seed,$upgraded,$offlineSnapshot,$recovered,$rolledBack)){Copy-Item -LiteralPath $report -Destination 'storage-recovery-report'}
    Write-Host 'PASS actual 0.5.2 -> candidate upgrade, storage outage, recovery, closed baseline backup rollback.'
} catch {
    New-Item -ItemType Directory -Path 'storage-recovery-report' -Force | Out-Null
    (Log-Snapshot).Values | Set-Content -LiteralPath 'storage-recovery-report/guest-logs.txt' -Encoding utf8NoBOM
    Write-Host (($_ | Out-String).Trim())
    throw
} finally {
    Stop-Fixture $secondary
    Stop-Fixture $main
}
