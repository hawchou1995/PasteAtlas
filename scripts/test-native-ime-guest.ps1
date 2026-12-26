$ErrorActionPreference = 'Stop'

function Test-NativeImeGuestGuard {
    param(
        [string]$GitHubActions,
        [string]$RunnerEnvironment,
        [string]$RunnerOs,
        [string]$RunnerTemp,
        [bool]$UserInteractive,
        [int]$SessionId,
        [string]$ApartmentState
    )

    if ($GitHubActions -cne 'true' -or $RunnerEnvironment -cne 'github-hosted' -or $RunnerOs -cne 'Windows') { return $false }
    if ([string]::IsNullOrWhiteSpace($RunnerTemp) -or $RunnerTemp -match '[\x00-\x1f"]') { return $false }
    $driveAbsolute = $RunnerTemp -match '^[A-Za-z]:[\\/][^"]*'
    $uncAbsolute = $RunnerTemp -match '^\\\\[^\\/]+[\\/][^\\/]+'
    if (-not ($driveAbsolute -or $uncAbsolute)) { return $false }

    return ($UserInteractive -and $SessionId -gt 0 -and $ApartmentState -ceq 'STA')
}

function Test-NativeImeCandidateEvidence {
    param([System.Collections.IDictionary]$Evidence)

    if (-not [bool]$Evidence['candidate']) { return $false }
    $source = [string]$Evidence['candidateSource']
    $count = [int]$Evidence['candidateCount']
    if ($source -eq 'imm') {
        return ([bool]$Evidence['immCandidateEnumerated'] -and $count -gt 0)
    }
    if ($source -eq 'physical-selection') {
        return (
            $count -eq 0 -and -not [bool]$Evidence['immCandidateEnumerated'] -and
            [int]$Evidence['selectionAttemptCount'] -eq 4 -and
            [int]$Evidence['selectionCommitCount'] -eq 4 -and
            [bool]$Evidence['physicalCommitObserved'] -and
            [bool]$Evidence['selectionPreeditVerified'] -and
            [bool]$Evidence['selectionRepeatStable'] -and
            [bool]$Evidence['selectionDistinct'] -and
            [bool]$Evidence['committed'] -and
            [bool]$Evidence['committedNonAscii'] -and
            [bool]$Evidence['physicalKeysOnly']
        )
    }
    return $false
}

function Resolve-NativeImeOutcome {
    param([System.Collections.IDictionary]$Evidence)

    $layoutCount = [int]$Evidence['layoutCount']
    $eastCount = [int]$Evidence['eastAsianLayoutCount']
    $focusReady = [bool]$Evidence['focusReady']
    $imeContext = [bool]$Evidence['imeContext']
    $switched = [bool]$Evidence['switched']
    $composition = [bool]$Evidence['composition']
    $compositionLength = [int]$Evidence['compositionLength']
    $preeditIsolated = [bool]$Evidence['preeditIsolated']
    $candidate = [bool]$Evidence['candidate']
    $committed = [bool]$Evidence['committed']
    $committedNonAscii = [bool]$Evidence['committedNonAscii']
    $restored = [bool]$Evidence['restored']
    $physicalKeysOnly = [bool]$Evidence['physicalKeysOnly']

    $switchOk = $focusReady -and $imeContext -and [bool]$Evidence['imeOpen'] -and $switched -and $layoutCount -gt 0 -and $eastCount -gt 0
    $compositionOk = $composition -and $compositionLength -gt 0 -and $preeditIsolated
    $candidateOk = Test-NativeImeCandidateEvidence -Evidence $Evidence
    $commitOk = $committed -and $committedNonAscii -and $physicalKeysOnly

    if ($switchOk -and $compositionOk -and $candidateOk -and $commitOk -and $restored) {
        return @{ status = 'pass'; stage = 'complete'; reasonCode = 'verified' }
    }
    if ($eastCount -le 0 -and -not ($switched -or $composition -or $candidate -or $committed)) {
        return @{ status = 'unavailable'; stage = 'probe-layouts'; reasonCode = 'no-east-asian-ime-layout' }
    }
    if (-not $focusReady) {
        return @{ status = 'unverified'; stage = 'focus'; reasonCode = 'focus-not-acquired' }
    }
    if (-not $switchOk) {
        return @{ status = 'unverified'; stage = 'activate'; reasonCode = 'layout-or-context-unverified' }
    }
    if (-not $compositionOk) {
        return @{ status = 'unverified'; stage = 'composition'; reasonCode = 'composition-evidence-missing' }
    }
    if (-not $candidateOk) {
        return @{ status = 'unverified'; stage = 'candidate'; reasonCode = 'candidate-evidence-missing' }
    }
    if (-not $physicalKeysOnly) {
        return @{ status = 'unverified'; stage = 'commit'; reasonCode = 'non-physical-input' }
    }
    if (-not $commitOk) {
        return @{ status = 'unverified'; stage = 'commit'; reasonCode = 'non-ascii-commit-missing' }
    }
    return @{ status = 'unverified'; stage = 'restore'; reasonCode = 'original-layout-restore-unverified' }
}

function New-NativeImeReport {
    param([System.Collections.IDictionary]$Evidence)

    $outcome = Resolve-NativeImeOutcome -Evidence $Evidence
    $preferred = [string]$Evidence['preferredLanguage']
    if ($preferred -notin @('zh-CN', 'ja-JP')) { $preferred = 'auto' }
    $candidateVerified = Test-NativeImeCandidateEvidence -Evidence $Evidence
    $source = [string]$Evidence['candidateSource']
    $candidateSource = $(if ($candidateVerified -and $source -in @('imm', 'physical-selection')) { $source } else { 'none' })

    $intFields = @('layoutCount', 'eastAsianLayoutCount', 'compositionLength', 'candidateCount', 'selectionAttemptCount', 'selectionCommitCount', 'elapsedMs')
    $numbers = @{}
    foreach ($field in $intFields) {
        $value = [int]$Evidence[$field]
        $numbers[$field] = $(if ($value -lt 0) { 0 } else { $value })
    }

    return [ordered]@{
        status                    = [string]$outcome.status
        stage                     = [string]$outcome.stage
        reasonCode                = [string]$outcome.reasonCode
        layoutCount               = $numbers.layoutCount
        eastAsianLayoutCount      = $numbers.eastAsianLayoutCount
        eastAsianLanguageInstalled = [bool]$Evidence['eastAsianLanguageInstalled']
        preferredLanguage         = $preferred
        imeContext                = [bool]$Evidence['imeContext']
        focusReady                = [bool]$Evidence['focusReady']
        switched                  = [bool]$Evidence['switched']
        imeOpen                   = [bool]$Evidence['imeOpen']
        composition               = [bool]$Evidence['composition']
        compositionLength         = $numbers.compositionLength
        preeditIsolated           = [bool]$Evidence['preeditIsolated']
        candidate                 = $candidateVerified
        candidateCount            = $numbers.candidateCount
        candidateSource           = $candidateSource
        immCandidateEnumerated    = [bool]$Evidence['immCandidateEnumerated']
        selectionAttemptCount     = $numbers.selectionAttemptCount
        selectionCommitCount      = $numbers.selectionCommitCount
        physicalCommitObserved    = [bool]$Evidence['physicalCommitObserved']
        selectionPreeditVerified  = [bool]$Evidence['selectionPreeditVerified']
        selectionRepeatStable     = [bool]$Evidence['selectionRepeatStable']
        selectionDistinct         = [bool]$Evidence['selectionDistinct']
        committed                 = [bool]$Evidence['committed']
        committedNonAscii         = [bool]$Evidence['committedNonAscii']
        restored                  = [bool]$Evidence['restored']
        physicalKeysOnly          = [bool]$Evidence['physicalKeysOnly']
        elapsedMs                 = $numbers.elapsedMs
    }
}

# Dot-sourcing loads only the pure decision functions above; guest execution never runs in that mode.
if ($MyInvocation.InvocationName -eq '.') { return }

$sessionId = [int](Get-Process -Id $PID).SessionId
$apartmentState = [string][Threading.Thread]::CurrentThread.GetApartmentState()
if (-not (Test-NativeImeGuestGuard -GitHubActions $env:GITHUB_ACTIONS -RunnerEnvironment $env:RUNNER_ENVIRONMENT -RunnerOs $env:RUNNER_OS -RunnerTemp $env:RUNNER_TEMP -UserInteractive ([Environment]::UserInteractive) -SessionId $sessionId -ApartmentState $apartmentState)) {
    throw 'Native IME guest requires GitHub-hosted Windows interactive session, STA, and absolute RUNNER_TEMP.'
}
if (-not [IO.Path]::IsPathFullyQualified($env:RUNNER_TEMP) -or -not (Test-Path -LiteralPath $env:RUNNER_TEMP -PathType Container)) {
    throw 'RUNNER_TEMP must be an existing absolute directory.'
}

$preferredLanguage = $env:PASTE3000_IME_PREFERRED_LANG
if ([string]::IsNullOrEmpty($preferredLanguage)) {
    $preferredLanguage = 'auto'
} elseif ($preferredLanguage -notin @('zh-CN', 'ja-JP')) {
    throw 'PASTE3000_IME_PREFERRED_LANG must be zh-CN or ja-JP when set.'
}

$reportDir = Join-Path $env:RUNNER_TEMP 'paste3000-native-host-report'
if (Test-Path -LiteralPath $reportDir) {
    if ((Get-Item -LiteralPath $reportDir -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Refusing reparse-point report directory.'
    }
} else {
    New-Item -ItemType Directory -Path $reportDir -ErrorAction Stop | Out-Null
}
$resolvedTemp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP -ErrorAction Stop).Path.TrimEnd('\')
$resolvedReportDir = (Resolve-Path -LiteralPath $reportDir -ErrorAction Stop).Path
if (-not $resolvedReportDir.StartsWith($resolvedTemp + '\', [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Report directory escaped RUNNER_TEMP.'
}
$reportPath = Join-Path $resolvedReportDir 'ime.json'
if (Test-Path -LiteralPath $reportPath) {
    if ((Get-Item -LiteralPath $reportPath -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'Refusing reparse-point report file.'
    }
}

Add-Type -AssemblyName System.Windows.Forms -ErrorAction Stop
Add-Type -AssemblyName System.Drawing -ErrorAction Stop

$nativeSource = @"
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;

public static class PasteAtlasImeProbe {
    private const uint GCS_COMPSTR = 0x0008;
    private const uint KEYEVENTF_KEYUP = 0x0002;
    private const uint KEYEVENTF_SCANCODE = 0x0008;

    [StructLayout(LayoutKind.Sequential)]
    public struct MOUSEINPUT {
        public int dx, dy;
        public uint mouseData, dwFlags, time;
        public IntPtr dwExtraInfo;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct KEYBDINPUT {
        public ushort wVk, wScan;
        public uint dwFlags, time;
        public IntPtr dwExtraInfo;
    }
    [StructLayout(LayoutKind.Explicit)]
    public struct INPUTUNION {
        [FieldOffset(0)] public MOUSEINPUT mi;
        [FieldOffset(0)] public KEYBDINPUT ki;
    }
    [StructLayout(LayoutKind.Sequential)]
    public struct INPUT {
        public uint type;
        public INPUTUNION u;
    }

    [DllImport("user32.dll")] private static extern int GetKeyboardLayoutList(int nItems, [Out] IntPtr[] lpList);
    [DllImport("user32.dll")] public static extern IntPtr GetKeyboardLayout(uint idThread);
    [DllImport("user32.dll")] public static extern IntPtr ActivateKeyboardLayout(IntPtr hkl, uint flags);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern uint MapVirtualKeyW(uint uCode, uint uMapType);
    [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);
    [DllImport("user32.dll", CharSet = CharSet.Unicode, SetLastError = true)] private static extern IntPtr CreateWindowExW(uint dwExStyle, string lpClassName, string lpWindowName, uint dwStyle, int x, int y, int nWidth, int nHeight, IntPtr hWndParent, IntPtr hMenu, IntPtr hInstance, IntPtr lpParam);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] private static extern IntPtr GetModuleHandleW(string lpModuleName);
    [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] public static extern bool DestroyWindow(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern bool IsWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern bool SetWindowTextW(IntPtr hWnd, string lpString);
    [DllImport("user32.dll")] private static extern int GetWindowTextLengthW(IntPtr hWnd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowTextW(IntPtr hWnd, StringBuilder lpString, int nMaxCount);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool BringWindowToTop(IntPtr hWnd);
    [DllImport("user32.dll")] public static extern IntPtr GetFocus();
    [DllImport("user32.dll")] private static extern IntPtr SetFocus(IntPtr hWnd);
    [DllImport("user32.dll")] private static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);

    [DllImport("imm32.dll")] public static extern bool ImmIsIME(IntPtr hkl);
    [DllImport("imm32.dll")] private static extern IntPtr ImmGetContext(IntPtr hWnd);
    [DllImport("imm32.dll")] private static extern bool ImmReleaseContext(IntPtr hWnd, IntPtr hIMC);
    [DllImport("imm32.dll")] private static extern bool ImmGetOpenStatus(IntPtr hIMC);
    [DllImport("imm32.dll")] private static extern bool ImmSetOpenStatus(IntPtr hIMC, bool fOpen);
    [DllImport("imm32.dll")] private static extern bool ImmGetConversionStatus(IntPtr hIMC, out uint lpfdwConversion, out uint lpfdwSentence);
    [DllImport("imm32.dll")] private static extern bool ImmSetConversionStatus(IntPtr hIMC, uint fdwConversion, uint fdwSentence);
    [DllImport("imm32.dll", EntryPoint = "ImmGetCompositionStringW")] private static extern int ImmGetCompositionString(IntPtr hIMC, uint dwIndex, IntPtr lpBuf, uint dwBufLen);
    [DllImport("imm32.dll", EntryPoint = "ImmGetCandidateListW")] private static extern uint ImmGetCandidateList(IntPtr hIMC, uint dwIndex, IntPtr lpCandList, uint dwBufLen);

    public static IntPtr[] GetKeyboardLayouts() {
        int count = GetKeyboardLayoutList(0, null);
        if (count <= 0) return new IntPtr[0];
        IntPtr[] list = new IntPtr[count];
        int actual = GetKeyboardLayoutList(count, list);
        if (actual <= 0) return new IntPtr[0];
        if (actual < count) Array.Resize(ref list, actual);
        return list;
    }

    public static IntPtr CreateOwnEdit(IntPtr parent) {
        IntPtr hwnd = CreateWindowExW(0x00000200, "EDIT", "", 0x50010080, 12, 12, 720, 32, parent, IntPtr.Zero, GetModuleHandleW(null), IntPtr.Zero);
        if (hwnd == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());
        return hwnd;
    }

    public static bool IsOwnedByCurrentProcess(IntPtr hwnd) {
        if (hwnd == IntPtr.Zero || !IsWindow(hwnd)) return false;
        uint pid;
        GetWindowThreadProcessId(hwnd, out pid);
        return pid == (uint)Process.GetCurrentProcess().Id;
    }

    public static void FocusOwnProbe(IntPtr formHwnd, IntPtr editHwnd) {
        IntPtr fg = GetForegroundWindow();
        uint fgPid;
        uint fgThread = fg == IntPtr.Zero ? 0 : GetWindowThreadProcessId(fg, out fgPid);
        uint currentThread = GetCurrentThreadId();
        bool attached = fgThread != 0 && fgThread != currentThread && AttachThreadInput(currentThread, fgThread, true);
        try {
            BringWindowToTop(formHwnd);
            SetForegroundWindow(formHwnd);
            SetFocus(editHwnd);
        } finally {
            if (attached) AttachThreadInput(currentThread, fgThread, false);
        }
    }

    public static void SendVirtualKey(ushort virtualKey) {
        uint scan = MapVirtualKeyW(virtualKey, 0);
        if (scan == 0) throw new InvalidOperationException("Virtual key has no hardware scan code.");
        INPUT[] inputs = new INPUT[2];
        inputs[0].type = 1;
        inputs[0].u.ki.wScan = (ushort)(scan & 0xFFFF);
        inputs[0].u.ki.dwFlags = KEYEVENTF_SCANCODE;
        inputs[1].type = 1;
        inputs[1].u.ki.wScan = (ushort)(scan & 0xFFFF);
        inputs[1].u.ki.dwFlags = KEYEVENTF_SCANCODE | KEYEVENTF_KEYUP;
        if (SendInput(2, inputs, Marshal.SizeOf(typeof(INPUT))) != 2) {
            throw new Win32Exception(Marshal.GetLastWin32Error(), "Physical scan-code SendInput failed.");
        }
    }

    public static bool GetImeMode(IntPtr hwnd, out bool open, out uint conversion, out uint sentence) {
        open = false; conversion = 0; sentence = 0;
        IntPtr himc = ImmGetContext(hwnd);
        if (himc == IntPtr.Zero) return false;
        try {
            open = ImmGetOpenStatus(himc);
            return ImmGetConversionStatus(himc, out conversion, out sentence);
        } finally {
            ImmReleaseContext(hwnd, himc);
        }
    }

    public static bool SetImeOpen(IntPtr hwnd, bool open) {
        IntPtr himc = ImmGetContext(hwnd);
        if (himc == IntPtr.Zero) return false;
        try { return ImmSetOpenStatus(himc, open); }
        finally { ImmReleaseContext(hwnd, himc); }
    }

    public static bool SetImeConversion(IntPtr hwnd, uint conversion, uint sentence) {
        IntPtr himc = ImmGetContext(hwnd);
        if (himc == IntPtr.Zero) return false;
        try { return ImmSetConversionStatus(himc, conversion, sentence); }
        finally { ImmReleaseContext(hwnd, himc); }
    }

    public static bool GetCompositionEvidence(IntPtr hwnd, out int length) {
        length = 0;
        IntPtr himc = ImmGetContext(hwnd);
        if (himc == IntPtr.Zero) return false;
        try {
            int bytes = ImmGetCompositionString(himc, GCS_COMPSTR, IntPtr.Zero, 0);
            // IMM_ERROR_NODATA means the previous composition has ended.
            if (bytes == -1) return true;
            if (bytes < 0) return false;
            if (bytes == 0) return true;
            if (bytes > 65536) return false;
            IntPtr buffer = Marshal.AllocHGlobal(bytes + 2);
            try {
                Marshal.WriteInt16(buffer, bytes, 0);
                int read = ImmGetCompositionString(himc, GCS_COMPSTR, buffer, (uint)bytes);
                if (read < 0) return false;
                length = read / 2;
                return true;
            } finally {
                Marshal.FreeHGlobal(buffer);
            }
        } finally {
            ImmReleaseContext(hwnd, himc);
        }
    }

    public static bool GetCandidateEvidence(IntPtr hwnd, out int count, out int nonAsciiCount) {
        count = 0; nonAsciiCount = 0;
        IntPtr himc = ImmGetContext(hwnd);
        if (himc == IntPtr.Zero) return false;
        try {
            uint bytes = ImmGetCandidateList(himc, 0, IntPtr.Zero, 0);
            if (bytes == 0) return true;
            if (bytes < 28 || bytes > 1048576) return false;
            IntPtr buffer = Marshal.AllocHGlobal((int)bytes + 4);
            try {
                for (int i = 0; i < (int)bytes; i += 4) Marshal.WriteInt32(buffer, i, 0);
                uint got = ImmGetCandidateList(himc, 0, buffer, bytes);
                if (got == 0) return true;
                if (got < 28) return false;
                int itemCount = Marshal.ReadInt32(buffer, 8);
                if (itemCount < 0 || itemCount > 1024 || 24 + itemCount * 4 > (int)got) return false;
                for (int i = 0; i < itemCount; i++) {
                    int offset = Marshal.ReadInt32(buffer, 24 + i * 4);
                    if (offset <= 0 || offset >= (int)got) continue;
                    bool any = false, nonAscii = false;
                    for (int pos = offset; pos + 1 < (int)got; pos += 2) {
                        ushort ch = (ushort)Marshal.ReadInt16(buffer, pos);
                        if (ch == 0) break;
                        any = true;
                        if (ch > 127) nonAscii = true;
                    }
                    if (any) {
                        count++;
                        if (nonAscii) nonAsciiCount++;
                    }
                }
                return true;
            } finally {
                Marshal.FreeHGlobal(buffer);
            }
        } finally {
            ImmReleaseContext(hwnd, himc);
        }
    }

    public static bool GetCommittedEvidence(IntPtr hwnd, out int charCount, out int nonAsciiCount) {
        charCount = 0; nonAsciiCount = 0;
        if (!IsWindow(hwnd)) return false;
        int length = GetWindowTextLengthW(hwnd);
        if (length < 0 || length > 1048576) return false;
        if (length == 0) return true;
        StringBuilder builder = new StringBuilder(length + 1);
        int copied = GetWindowTextW(hwnd, builder, builder.Capacity);
        charCount = copied;
        for (int i = 0; i < copied; i++) {
            if (builder[i] > 127) nonAsciiCount++;
        }
        return true;
    }

    public static bool GetHanCommitEvidence(IntPtr hwnd, out int charCount, out int hanCount, out int otherCount) {
        charCount = 0; hanCount = 0; otherCount = 0;
        if (!IsWindow(hwnd)) return false;
        int length = GetWindowTextLengthW(hwnd);
        if (length < 0 || length > 1048576) return false;
        if (length == 0) return true;
        StringBuilder builder = new StringBuilder(length + 1);
        int copied = GetWindowTextW(hwnd, builder, builder.Capacity);
        charCount = copied;
        for (int i = 0; i < copied; i++) {
            int code = builder[i];
            bool isHan = (code >= 0x3400 && code <= 0x4DBF) || (code >= 0x4E00 && code <= 0x9FFF) || (code >= 0xF900 && code <= 0xFAFF);
            if (isHan) hanCount++; else otherCount++;
        }
        return true;
    }

    private static string[] selectionSamples = new string[4];

    public static void ClearSelectionSamples() {
        for (int i = 0; i < selectionSamples.Length; i++) selectionSamples[i] = null;
    }

    public static bool CaptureSelectionSample(IntPtr hwnd, int slot) {
        if (slot < 0 || slot >= selectionSamples.Length || !IsWindow(hwnd)) return false;
        int length = GetWindowTextLengthW(hwnd);
        if (length <= 0 || length > 1024) return false;
        StringBuilder builder = new StringBuilder(length + 1);
        int copied = GetWindowTextW(hwnd, builder, builder.Capacity);
        if (copied != length) return false;
        selectionSamples[slot] = builder.ToString();
        return true;
    }

    public static bool SelectionSamplesEqual(int first, int second) {
        if (first < 0 || first >= selectionSamples.Length || second < 0 || second >= selectionSamples.Length) return false;
        string a = selectionSamples[first];
        string b = selectionSamples[second];
        return a != null && a.Length > 0 && string.Equals(a, b, StringComparison.Ordinal);
    }
}
"@
Add-Type -TypeDefinition $nativeSource -ErrorAction Stop

function Invoke-ImePump([int]$Milliseconds) {
    $pumpTimer = [Diagnostics.Stopwatch]::StartNew()
    do {
        [System.Windows.Forms.Application]::DoEvents()
        if ($pumpTimer.ElapsedMilliseconds -lt $Milliseconds) { Start-Sleep -Milliseconds 25 }
    } while ($pumpTimer.ElapsedMilliseconds -lt $Milliseconds)
}

function Wait-ImeUntil([scriptblock]$Predicate, [int]$TimeoutMs) {
    $waitTimer = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $Predicate) { return $true }
        [System.Windows.Forms.Application]::DoEvents()
        Start-Sleep -Milliseconds 30
    } while ($waitTimer.ElapsedMilliseconds -lt $TimeoutMs -and [DateTime]::UtcNow -lt $script:imeGuestDeadlineUtc)
    return $false
}

$script:imeFormHandle = [IntPtr]::Zero
$script:imeEditHandle = [IntPtr]::Zero
function Assert-OwnImeFocus {
    if ($script:imeFormHandle.ToInt64() -eq 0 -or $script:imeEditHandle.ToInt64() -eq 0) {
        throw 'Probe window handles are not initialized.'
    }
    $foregroundOk = [PasteAtlasImeProbe]::GetForegroundWindow().ToInt64() -eq $script:imeFormHandle.ToInt64()
    $focusOk = [PasteAtlasImeProbe]::GetFocus().ToInt64() -eq $script:imeEditHandle.ToInt64()
    if (-not $foregroundOk -or -not $focusOk -or -not [PasteAtlasImeProbe]::IsOwnedByCurrentProcess($script:imeEditHandle)) {
        throw 'Keyboard focus left the owned IME probe control; key synthesis aborted.'
    }
}

function Read-ImeComposition([IntPtr]$Hwnd) {
    [int]$length = 0
    $ok = [PasteAtlasImeProbe]::GetCompositionEvidence($Hwnd, [ref]$length)
    return [pscustomobject]@{ Ok = [bool]$ok; Length = [int]$length }
}

function Read-ImeCandidates([IntPtr]$Hwnd) {
    [int]$count = 0
    [int]$nonAscii = 0
    $ok = [PasteAtlasImeProbe]::GetCandidateEvidence($Hwnd, [ref]$count, [ref]$nonAscii)
    return [pscustomobject]@{ Ok = [bool]$ok; Count = [int]$count; NonAscii = [int]$nonAscii }
}

function Read-ImeCommitted([IntPtr]$Hwnd) {
    [int]$chars = 0
    [int]$nonAscii = 0
    $ok = [PasteAtlasImeProbe]::GetCommittedEvidence($Hwnd, [ref]$chars, [ref]$nonAscii)
    return [pscustomobject]@{ Ok = [bool]$ok; Chars = [int]$chars; NonAscii = [int]$nonAscii }
}

function Assert-OwnImeTargetReady($Target) {
    Assert-OwnImeFocus
    if (-not [PasteAtlasImeProbe]::IsOwnedByCurrentProcess($script:imeFormHandle)) {
        throw 'Probe window ownership left the current process; key synthesis aborted.'
    }
    $currentLayout = [PasteAtlasImeProbe]::GetKeyboardLayout(0)
    if (($currentLayout.ToInt64() -band 0xffff) -ne [int]$Target.LangId -or -not [PasteAtlasImeProbe]::ImmIsIME($currentLayout)) {
        throw 'Switched IME layout is no longer active; key synthesis aborted.'
    }
}

function Invoke-ImeKeySelectionProbe([IntPtr]$Hwnd, $Target) {
    [PasteAtlasImeProbe]::ClearSelectionSamples()
    $attemptCount = 0
    $commitCount = 0
    $preeditVerified = $true
    $physicalObserved = $false
    $samples = @($false, $false, $false, $false)
    $digits = @(1, 2, 1, 2)
    $lastCommitted = $false
    $lastNonAscii = $false

    try {
        for ($index = 0; $index -lt $digits.Count; $index++) {
            Assert-OwnImeTargetReady -Target $Target
            if ((Read-ImeComposition $Hwnd).Length -gt 0) {
                [PasteAtlasImeProbe]::SendVirtualKey(0x1B)
                $null = Wait-ImeUntil -Predicate { (Read-ImeComposition $Hwnd).Length -eq 0 } -TimeoutMs 3000
            }
            $null = [PasteAtlasImeProbe]::SetWindowTextW($Hwnd, '')
            Invoke-ImePump -Milliseconds 120
            $cleanComp = Read-ImeComposition $Hwnd
            $cleanEdit = Read-ImeCommitted $Hwnd
            if (-not $cleanComp.Ok -or $cleanComp.Length -ne 0 -or -not $cleanEdit.Ok -or $cleanEdit.Chars -ne 0) {
                $preeditVerified = $false
                break
            }

            foreach ($ch in 'nihao'.ToCharArray()) {
                Assert-OwnImeTargetReady -Target $Target
                $code = [int][char]$ch
                [PasteAtlasImeProbe]::SendVirtualKey([uint16]($code - 32))
                Invoke-ImePump -Milliseconds 60
            }

            $null = Wait-ImeUntil -Predicate { (Read-ImeComposition $Hwnd).Length -gt 0 } -TimeoutMs 4000
            $roundComp = Read-ImeComposition $Hwnd
            $roundPreEdit = Read-ImeCommitted $Hwnd
            $roundPreOk = ($roundComp.Ok -and $roundComp.Length -gt 0 -and $roundPreEdit.Ok -and $roundPreEdit.Chars -eq 0)
            if (-not $roundPreOk) {
                $preeditVerified = $false
                break
            }

            Assert-OwnImeTargetReady -Target $Target
            $attemptCount++
            [PasteAtlasImeProbe]::SendVirtualKey([uint16](0x30 + $digits[$index]))
            $null = Wait-ImeUntil -Predicate { (Read-ImeComposition $Hwnd).Length -eq 0 -and (Read-ImeCommitted $Hwnd).Chars -gt 0 } -TimeoutMs 6000
            Invoke-ImePump -Milliseconds 200

            $afterComp = Read-ImeComposition $Hwnd
            [int]$hanChars = 0
            [int]$hanCount = 0
            [int]$otherCount = 0
            $hanReadOk = [PasteAtlasImeProbe]::GetHanCommitEvidence($Hwnd, [ref]$hanChars, [ref]$hanCount, [ref]$otherCount)
            $afterCommit = Read-ImeCommitted $Hwnd
            if ($afterCommit.Ok) {
                $lastCommitted = ($afterCommit.Chars -gt 0 -and $afterCommit.NonAscii -gt 0)
                $lastNonAscii = ($afterCommit.NonAscii -gt 0)
            }
            $roundCommitOk = ($afterComp.Ok -and $afterComp.Length -eq 0 -and $hanReadOk -and $hanChars -gt 0 -and $hanCount -eq $hanChars -and $otherCount -eq 0)
            if (-not $roundCommitOk) {
                if (-not ($afterComp.Ok -and $afterComp.Length -eq 0)) { $preeditVerified = $false }
                continue
            }
            $commitCount++
            $physicalObserved = $true
            $samples[$index] = [PasteAtlasImeProbe]::CaptureSelectionSample($Hwnd, $index)
        }

        $preeditVerified = ($preeditVerified -and $attemptCount -eq 4)
        $repeatStable = ($samples[0] -and $samples[1] -and $samples[2] -and $samples[3] -and
            [PasteAtlasImeProbe]::SelectionSamplesEqual(0, 2) -and [PasteAtlasImeProbe]::SelectionSamplesEqual(1, 3))
        $distinct = ($samples[0] -and $samples[1] -and -not [PasteAtlasImeProbe]::SelectionSamplesEqual(0, 1))
        $passed = ($attemptCount -eq 4 -and $commitCount -eq 4 -and $preeditVerified -and $repeatStable -and $distinct)
    } finally {
        [PasteAtlasImeProbe]::ClearSelectionSamples()
    }

    return [pscustomobject]@{
        Passed               = [bool]$passed
        AttemptCount         = [int]$attemptCount
        CommitCount          = [int]$commitCount
        PhysicalCommitObserved = [bool]$physicalObserved
        PreeditVerified      = [bool]$preeditVerified
        RepeatStable         = [bool]$repeatStable
        Distinct             = [bool]$distinct
        Committed            = [bool]$lastCommitted
        CommittedNonAscii    = [bool]$lastNonAscii
    }
}

$timer = [Diagnostics.Stopwatch]::StartNew()
$script:imeGuestDeadlineUtc = [DateTime]::UtcNow.AddSeconds(90)
$reportEvidence = [ordered]@{
    layoutCount                = 0
    eastAsianLayoutCount       = 0
    eastAsianLanguageInstalled = $false
    preferredLanguage          = $preferredLanguage
    imeContext                 = $false
    focusReady                 = $false
    switched                   = $false
    imeOpen                    = $false
    composition                = $false
    compositionLength          = 0
    preeditIsolated            = $false
    candidate                  = $false
    candidateCount             = 0
    candidateSource            = 'none'
    immCandidateEnumerated     = $false
    selectionAttemptCount      = 0
    selectionCommitCount       = 0
    physicalCommitObserved     = $false
    selectionPreeditVerified   = $false
    selectionRepeatStable      = $false
    selectionDistinct          = $false
    committed                  = $false
    committedNonAscii          = $false
    restored                   = $false
    physicalKeysOnly           = $true
    elapsedMs                  = 0
}

$form = $null
$edit = [IntPtr]::Zero
$originalHkl = [PasteAtlasImeProbe]::GetKeyboardLayout(0)
$originalIsIme = [PasteAtlasImeProbe]::ImmIsIME($originalHkl)
$originalModeKnown = $false
$originalOpen = $false
[uint32]$originalConv = 0
[uint32]$originalSentence = 0
$layoutTouched = $false
$fatalError = $null
$report = $null

try {
    $userLanguages = @(Get-WinUserLanguageList -ErrorAction Stop)
    $reportEvidence['eastAsianLanguageInstalled'] = @($userLanguages | Where-Object { [string]$_.LanguageTag -in @('zh-CN', 'ja-JP') }).Count -gt 0

    $targets = @()
    foreach ($hkl in @([PasteAtlasImeProbe]::GetKeyboardLayouts())) {
        $langId = [int]($hkl.ToInt64() -band 0xffff)
        $isChinese = $langId -in @(0x0804, 0x0404, 0x0c04, 0x1004, 0x1404)
        $isJapanese = $langId -eq 0x0411
        if (-not ($isChinese -or $isJapanese) -or -not [PasteAtlasImeProbe]::ImmIsIME($hkl)) { continue }

        $tag = $(if ($isJapanese) { 'ja-JP' } else { 'zh-CN' })
        $baseRank = $(if (($tag -eq $preferredLanguage) -or (($preferredLanguage -eq 'auto') -and ($tag -eq 'zh-CN'))) { 0 } else { 20 })
        $exactRank = $(if (($tag -eq 'zh-CN' -and $langId -eq 0x0804) -or ($tag -eq 'ja-JP' -and $langId -eq 0x0411)) { 0 } else { 2 })
        $targets += [pscustomobject]@{ Hkl = $hkl; LangId = $langId; Tag = $tag; Rank = $baseRank + $exactRank }
    }
    $targets = @($targets | Sort-Object -Property Rank, LangId)
    $reportEvidence['layoutCount'] = @([PasteAtlasImeProbe]::GetKeyboardLayouts()).Count
    $reportEvidence['eastAsianLayoutCount'] = $targets.Count

    if ($targets.Count -gt 0) {
        $target = $targets[0]
        $reportEvidence['preferredLanguage'] = $target.Tag

        $form = [System.Windows.Forms.Form]::new()
        $form.Text = 'PasteAtlas IME probe'
        $form.StartPosition = [System.Windows.Forms.FormStartPosition]::Manual
        $form.Location = New-Object System.Drawing.Point(80, 80)
        $form.ClientSize = New-Object System.Drawing.Size(760, 80)
        $form.TopMost = $true
        $form.Show()
        $form.Activate()
        $script:imeFormHandle = $form.Handle
        $edit = [PasteAtlasImeProbe]::CreateOwnEdit($form.Handle)
        $script:imeEditHandle = $edit
        if (-not [PasteAtlasImeProbe]::IsOwnedByCurrentProcess($form.Handle) -or -not [PasteAtlasImeProbe]::IsOwnedByCurrentProcess($edit)) {
            throw 'Probe window ownership check failed.'
        }

        $reportEvidence['focusReady'] = Wait-ImeUntil -Predicate {
            [PasteAtlasImeProbe]::FocusOwnProbe($form.Handle, $edit)
            ([PasteAtlasImeProbe]::GetForegroundWindow().ToInt64() -eq $form.Handle.ToInt64() -and
                [PasteAtlasImeProbe]::GetFocus().ToInt64() -eq $edit.ToInt64())
        } -TimeoutMs 5000

        if ($reportEvidence['focusReady']) {
            [bool]$modeOpen = $false
            [uint32]$modeConv = 0
            [uint32]$modeSentence = 0
            if ([PasteAtlasImeProbe]::GetImeMode($edit, [ref]$modeOpen, [ref]$modeConv, [ref]$modeSentence)) {
                $originalModeKnown = $true
                $originalOpen = $modeOpen
                $originalConv = $modeConv
                $originalSentence = $modeSentence
            }

            $layoutTouched = $true
            $null = [PasteAtlasImeProbe]::ActivateKeyboardLayout($target.Hkl, 1)
            $reportEvidence['switched'] = Wait-ImeUntil -Predicate {
                $current = [PasteAtlasImeProbe]::GetKeyboardLayout(0)
                (($current.ToInt64() -band 0xffff) -eq $target.LangId -and [PasteAtlasImeProbe]::ImmIsIME($current))
            } -TimeoutMs 6000

            if ($reportEvidence['switched']) {
                [PasteAtlasImeProbe]::FocusOwnProbe($form.Handle, $edit)
                Invoke-ImePump -Milliseconds 150
                Assert-OwnImeFocus

                $null = [PasteAtlasImeProbe]::SetImeOpen($edit, $true)
                $null = [PasteAtlasImeProbe]::SetImeConversion($edit, ($modeConv -bor 1), $modeSentence)
                Invoke-ImePump -Milliseconds 150
                [bool]$targetOpen = $false
                [uint32]$targetConv = 0
                [uint32]$targetSentence = 0
                $reportEvidence['imeContext'] = [PasteAtlasImeProbe]::GetImeMode($edit, [ref]$targetOpen, [ref]$targetConv, [ref]$targetSentence)
                $reportEvidence['imeOpen'] = [bool]$targetOpen

                $null = [PasteAtlasImeProbe]::SetWindowTextW($edit, '')
                $sequence = $(if ($target.Tag -eq 'ja-JP') { 'konnichiha' } else { 'nihao' })
                foreach ($ch in $sequence.ToCharArray()) {
                    Assert-OwnImeFocus
                    $code = [int][char]$ch
                    if ($code -lt 97 -or $code -gt 122) { throw 'Fixed IME probe sequence contains an unexpected key.' }
                    [PasteAtlasImeProbe]::SendVirtualKey([uint16]($code - 32))
                    Invoke-ImePump -Milliseconds 60
                }

                $null = Wait-ImeUntil -Predicate { (Read-ImeComposition $edit).Length -gt 0 } -TimeoutMs 6000
                $compSnap = Read-ImeComposition $edit
                $preCommitEdit = Read-ImeCommitted $edit
                $reportEvidence['composition'] = ($compSnap.Ok -and $compSnap.Length -gt 0)
                $reportEvidence['compositionLength'] = [Math]::Max(0, $compSnap.Length)
                $reportEvidence['preeditIsolated'] = ($preCommitEdit.Ok -and $preCommitEdit.Chars -eq 0)

                if ($reportEvidence['composition']) {
                    if ($target.Tag -eq 'ja-JP') {
                        for ($attempt = 0; $attempt -lt 3 -and $reportEvidence['candidateCount'] -eq 0; $attempt++) {
                            Assert-OwnImeFocus
                            [PasteAtlasImeProbe]::SendVirtualKey(0x20)
                            $null = Wait-ImeUntil -Predicate { (Read-ImeCandidates $edit).Count -gt 0 } -TimeoutMs 3000
                            $candSnap = Read-ImeCandidates $edit
                            $reportEvidence['candidateCount'] = [Math]::Max(0, $candSnap.Count)
                        }
                    } else {
                        $null = Wait-ImeUntil -Predicate { (Read-ImeCandidates $edit).Count -gt 0 } -TimeoutMs 5000
                    }
                    $finalCand = Read-ImeCandidates $edit
                    $reportEvidence['candidateCount'] = [Math]::Max(0, $finalCand.Count)
                    $reportEvidence['candidate'] = ($finalCand.Ok -and $finalCand.Count -gt 0 -and $finalCand.NonAscii -gt 0)
                    $reportEvidence['immCandidateEnumerated'] = [bool]$reportEvidence['candidate']
                    if ($reportEvidence['candidate']) { $reportEvidence['candidateSource'] = 'imm' }

                    if (-not $reportEvidence['candidate'] -and $target.Tag -eq 'zh-CN' -and $reportEvidence['preeditIsolated']) {
                        $keyProbe = Invoke-ImeKeySelectionProbe -Hwnd $edit -Target $target
                        $reportEvidence['selectionAttemptCount'] = $keyProbe.AttemptCount
                        $reportEvidence['selectionCommitCount'] = $keyProbe.CommitCount
                        $reportEvidence['physicalCommitObserved'] = $keyProbe.PhysicalCommitObserved
                        $reportEvidence['selectionPreeditVerified'] = $keyProbe.PreeditVerified
                        $reportEvidence['selectionRepeatStable'] = $keyProbe.RepeatStable
                        $reportEvidence['selectionDistinct'] = $keyProbe.Distinct
                        $reportEvidence['committed'] = $keyProbe.Committed
                        $reportEvidence['committedNonAscii'] = $keyProbe.CommittedNonAscii
                        if ($keyProbe.Passed) {
                            $reportEvidence['candidate'] = $true
                            $reportEvidence['candidateSource'] = 'physical-selection'
                        }
                    }
                }

                if ($reportEvidence['candidate'] -and $reportEvidence['candidateSource'] -eq 'imm') {
                    Assert-OwnImeFocus
                    $commitVk = [uint16]0x20
                    if ($target.Tag -eq 'ja-JP') { $commitVk = [uint16]0x0D }
                    [PasteAtlasImeProbe]::SendVirtualKey($commitVk)
                    $null = Wait-ImeUntil -Predicate { (Read-ImeCommitted $edit).NonAscii -gt 0 } -TimeoutMs 6000
                    $commitSnap = Read-ImeCommitted $edit
                    $reportEvidence['committedNonAscii'] = ($commitSnap.Ok -and $commitSnap.NonAscii -gt 0)
                    $reportEvidence['committed'] = ($commitSnap.Ok -and $commitSnap.Chars -gt 0 -and $commitSnap.NonAscii -gt 0)
                }
            }
        }
    }
} catch {
    $fatalError = $_
} finally {
    $script:imeGuestDeadlineUtc = [DateTime]::UtcNow.AddSeconds(12)
    $restoredOk = $true
    try {
        if ($layoutTouched -and $originalHkl.ToInt64() -ne 0) {
            $null = [PasteAtlasImeProbe]::ActivateKeyboardLayout($originalHkl, 1)
        }
        if ($originalHkl.ToInt64() -ne 0) {
            $layoutBack = Wait-ImeUntil -Predicate {
                $cur = [PasteAtlasImeProbe]::GetKeyboardLayout(0)
                (($cur.ToInt64() -band 0xffff) -eq ($originalHkl.ToInt64() -band 0xffff) -and [PasteAtlasImeProbe]::ImmIsIME($cur) -eq $originalIsIme)
            } -TimeoutMs 5000
            if (-not $layoutBack) { $restoredOk = $false }
        }
        if ($originalModeKnown -and $edit.ToInt64() -ne 0 -and [PasteAtlasImeProbe]::IsWindow($edit)) {
            [bool]$nowOpen = $false
            [uint32]$nowConv = 0
            [uint32]$nowSentence = 0
            $modeReadOk = [PasteAtlasImeProbe]::GetImeMode($edit, [ref]$nowOpen, [ref]$nowConv, [ref]$nowSentence)
            if ($modeReadOk -and $nowOpen -ne $originalOpen) {
                if (-not [PasteAtlasImeProbe]::SetImeOpen($edit, $originalOpen)) { $restoredOk = $false }
            }
            if ($modeReadOk -and (($nowConv -band 1) -ne ($originalConv -band 1))) {
                if (-not [PasteAtlasImeProbe]::SetImeConversion($edit, $originalConv, $originalSentence)) { $restoredOk = $false }
            }
            $verifyModeOk = [PasteAtlasImeProbe]::GetImeMode($edit, [ref]$nowOpen, [ref]$nowConv, [ref]$nowSentence)
            if (-not $verifyModeOk -or $nowOpen -ne $originalOpen -or (($nowConv -band 1) -ne ($originalConv -band 1))) {
                $restoredOk = $false
            }
        }
        if ($edit.ToInt64() -ne 0 -and [PasteAtlasImeProbe]::IsWindow($edit)) {
            if (-not [PasteAtlasImeProbe]::DestroyWindow($edit)) { $restoredOk = $false }
        }
        if ($null -ne $form) {
            $form.Close()
            $form.Dispose()
        }
    } catch {
        $restoredOk = $false
        if ($null -eq $fatalError) { $fatalError = $_ }
    }

    $reportEvidence['restored'] = $restoredOk
    $reportEvidence['elapsedMs'] = [int]$timer.ElapsedMilliseconds
    $report = New-NativeImeReport -Evidence $reportEvidence
    if ($null -ne $fatalError) {
        $report['status'] = 'unverified'
        if ($report['stage'] -ne 'restore') {
            $report['stage'] = 'error'
            $report['reasonCode'] = 'unexpected-error'
        }
    }
    [IO.File]::WriteAllText($reportPath, ($report | ConvertTo-Json -Depth 4), [Text.UTF8Encoding]::new($false))
}

if ($null -ne $fatalError) { throw $fatalError }
Write-Host "Native IME guest status=$($report.status) stage=$($report.stage) reasonCode=$($report.reasonCode)"
