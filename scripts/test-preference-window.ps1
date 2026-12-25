param([Parameter(Mandatory=$true)][string]$Exe,[string]$PaddlePackPath)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Preference window test is restricted to a disposable GitHub-hosted Windows guest.'
}
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) {
    throw 'Preference window check requires an interactive Windows guest.'
}
$profileRoot = Join-Path $env:LOCALAPPDATA 'app.pasteatlas.desktop'
if (Test-Path -LiteralPath $profileRoot) { throw 'Preference test requires a clean app profile.' }
$config = Join-Path $profileRoot 'prod\config'
New-Item -ItemType Directory -Path $config -Force | Out-Null
@{onboarding=@{completed=$true};appearance=@{language='en-US'};general=@{dockIcon=$false;autoStart=$false;runAsAdmin=$false};clipboard=@{capture=@{text=$false;html=$false;rtf=$false;image=$false;files=$false;imageOcr=$false}}} |
    ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $config 'settings.json') -Encoding utf8
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class PreferenceTaskbarTest {
    private delegate bool EnumProc(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll")] private static extern bool EnumWindows(EnumProc callback, IntPtr param);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int max);
    [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr hwnd);
    [DllImport("user32.dll")] private static extern int GetWindowLong(IntPtr hwnd, int index);
    [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr hwnd, uint cmd);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr hwnd, int cmd);
    public static IntPtr Find(uint pid, string title) {
        IntPtr result = IntPtr.Zero;
        EnumWindows((hwnd, _) => {
            uint owner; GetWindowThreadProcessId(hwnd, out owner);
            if (owner != pid) return true;
            var s = new StringBuilder(512);
            GetWindowText(hwnd, s, s.Capacity);
            if (!String.Equals(s.ToString(), title, StringComparison.Ordinal)) return true;
            result = hwnd; return false;
        }, IntPtr.Zero);
        return result;
    }
    public static bool TaskbarEligible(IntPtr hwnd) {
        const int GWL_EXSTYLE = -20, WS_EX_TOOLWINDOW = 0x80, WS_EX_APPWINDOW = 0x40000;
        const uint GW_OWNER = 4;
        int style = GetWindowLong(hwnd, GWL_EXSTYLE);
        return (style & WS_EX_TOOLWINDOW) == 0 &&
            (GetWindow(hwnd, GW_OWNER) == IntPtr.Zero || (style & WS_EX_APPWINDOW) != 0);
    }
}
'@
function Wait-Until([scriptblock]$Predicate,[string]$Failure) {
    $sw=[Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $Predicate) { return }
        Start-Sleep -Milliseconds 200
    } while ($sw.Elapsed.TotalSeconds -lt 30)
    throw $Failure
}
function Start-SecondInstance {
    $second=Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru
    $sw=[Diagnostics.Stopwatch]::StartNew()
    if (!$second.WaitForExit(30000)) {
        $second.Refresh()
        Write-Host "Second instance still running after 30s; main PID=$($main.Id), second PID=$($second.Id), responding=$($second.Responding)"
        Stop-Process -Id $second.Id -Force
        throw 'Second instance did not forward and exit.'
    }
}
$main=Start-Process -FilePath $Exe -WindowStyle Hidden -PassThru
try {
    Wait-Until {
        $logs=Get-ChildItem -LiteralPath $profileRoot -Filter '*.log' -File -Recurse -ErrorAction SilentlyContinue
        @($logs | Where-Object { Select-String -LiteralPath $_.FullName -SimpleMatch 'clipboard watcher started' -Quiet }).Count -gt 0
    } 'Clipboard watcher not ready.'
    Start-SecondInstance
    Wait-Until {
        $hwnd=[PreferenceTaskbarTest]::Find($main.Id,'Paste3000 Preference')
        $hwnd -ne [IntPtr]::Zero -and [PreferenceTaskbarTest]::IsWindowVisible($hwnd)
    } 'Preferences did not open from second launch.'
    $hwnd=[PreferenceTaskbarTest]::Find($main.Id,'Paste3000 Preference')
    if (![PreferenceTaskbarTest]::TaskbarEligible($hwnd)) { throw 'Preferences has tool-window or owned-window style that excludes it from the taskbar.' }
    [void][PreferenceTaskbarTest]::ShowWindowAsync($hwnd,6)
    Wait-Until { [PreferenceTaskbarTest]::IsIconic($hwnd) } 'Preferences did not minimize.'
    Start-SecondInstance
    Wait-Until { [PreferenceTaskbarTest]::IsWindowVisible($hwnd) -and ![PreferenceTaskbarTest]::IsIconic($hwnd) } 'Preferences did not restore.'
    if (![PreferenceTaskbarTest]::TaskbarEligible($hwnd)) { throw 'Restored Preferences is not taskbar-eligible.' }
    Write-Host 'PASS: preferences is a visible taskbar-eligible native window with dockIcon=false, and minimizes/restores through the single-instance launch path.'
    if($PaddlePackPath){
        $pack=(Resolve-Path -LiteralPath $PaddlePackPath).Path
        & powershell.exe -NoLogo -NoProfile -NonInteractive -File "$PSScriptRoot/test-paddle-plugin-preference.ps1" -WindowHandle ($hwnd.ToInt64()) -AppProcessId $main.Id -PackPath $pack
        if($LASTEXITCODE -ne 0){throw 'Paddle preference UI smoke failed'}
    }
} catch {
    $main.Refresh()
    Write-Host "Preference smoke failed. App PID=$($main.Id), exited=$($main.HasExited)"
    Get-ChildItem -LiteralPath $profileRoot -Filter '*.log' -File -Recurse -ErrorAction SilentlyContinue | ForEach-Object { Get-Content -LiteralPath $_.FullName -Tail 100 }
    throw
} finally {
    $main.Refresh()
    if (!$main.HasExited) { Stop-Process -Id $main.Id -Force; $main.WaitForExit() }
}
