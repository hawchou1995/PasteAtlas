param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference='Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') { throw 'Disposable guest only.' }
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) { throw 'No interactive guest session.' }
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class NativeReadonlyWindow {
 [StructLayout(LayoutKind.Sequential)] public struct RECT {public int left,top,right,bottom;}
 [StructLayout(LayoutKind.Sequential)] public struct POINT {public int x,y;}
 [StructLayout(LayoutKind.Sequential)] public struct MONITORINFO {public int cbSize; public RECT rcMonitor,rcWork; public int dwFlags;}
 [DllImport("user32.dll")] public static extern IntPtr MonitorFromWindow(IntPtr h, uint flags);
 [DllImport("user32.dll", CharSet=CharSet.Auto)] public static extern bool GetMonitorInfo(IntPtr h, ref MONITORINFO info);
 [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h,IntPtr after,int x,int y,int cx,int cy,uint flags);
 [DllImport("user32.dll")] public static extern bool GetClientRect(IntPtr h, out RECT r);
 [DllImport("user32.dll")] public static extern bool ClientToScreen(IntPtr h, ref POINT p);
 [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
 [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
 [DllImport("user32.dll")] public static extern bool SetProcessDPIAware();
 [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
}
"@
[NativeReadonlyWindow]::SetProcessDPIAware() | Out-Null
$exePath=(Resolve-Path -LiteralPath $Exe).Path
$out=Join-Path $env:RUNNER_TEMP 'paste3000-native-readonly-report'
if(Test-Path -LiteralPath $out) { throw "Report directory already exists" }
New-Item -ItemType Directory -Path $out | Out-Null
$results=@()
$oldScale=$env:SLINT_SCALE_FACTOR
try {
 foreach ($factor in @('1','1.25','1.5')) {
  $env:SLINT_SCALE_FACTOR=$factor
  $tag=$factor.Replace('.','_')
  $log=Join-Path $out "ui-$tag.log"
  $err=Join-Path $out "ui-$tag.err"
  $p=Start-Process -FilePath $exePath -ArgumentList '--guest-ui' -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError $err
  try {
   $sw=[Diagnostics.Stopwatch]::StartNew()
   do {
    Start-Sleep -Milliseconds 100
    $p.Refresh()
    $ready=(Test-Path -LiteralPath $log) -and (Select-String -LiteralPath $log -SimpleMatch 'SCREENSHOT_READY' -Quiet)
   } while(!$ready -and !$p.HasExited -and $sw.Elapsed.TotalSeconds -lt 90)
   if(!$ready -or $p.HasExited){ throw "Native UI failed to reach screenshot stage factor=$factor" }
   $p.Refresh(); $hwnd=$p.MainWindowHandle
   if($hwnd -eq [IntPtr]::Zero -or ![NativeReadonlyWindow]::IsWindowVisible($hwnd)){throw 'Missing visible native window'}
   # Position the lab's own window fully within this monitor work area.
   # A foreground test alone did not prevent taskbar occlusion at 150%.
   $monitor=[NativeReadonlyWindow]::MonitorFromWindow($hwnd,2)
   if($monitor -eq [IntPtr]::Zero){throw 'Missing native window monitor'}
   $mi=New-Object NativeReadonlyWindow+MONITORINFO
   $mi.cbSize=[Runtime.InteropServices.Marshal]::SizeOf($mi)
   if(![NativeReadonlyWindow]::GetMonitorInfo($monitor,[ref]$mi)){throw 'Cannot obtain monitor work area'}
   if(![NativeReadonlyWindow]::SetWindowPos($hwnd,[IntPtr]::Zero,$mi.rcWork.left,$mi.rcWork.top,0,0,0x15)){throw 'Cannot position lab window'}
   [NativeReadonlyWindow]::SetForegroundWindow($hwnd)|Out-Null
   Start-Sleep -Milliseconds 300
   if([NativeReadonlyWindow]::GetForegroundWindow() -ne $hwnd){ throw 'Cannot verify unobscured native screenshot' }
   $rect=New-Object NativeReadonlyWindow+RECT
   $point=New-Object NativeReadonlyWindow+POINT
   if(![NativeReadonlyWindow]::GetClientRect($hwnd,[ref]$rect) -or ![NativeReadonlyWindow]::ClientToScreen($hwnd,[ref]$point)){throw 'Cannot obtain client bounds'}
   $w=$rect.right-$rect.left; $h=$rect.bottom-$rect.top
   if($w -lt 300 -or $h -lt 300) { throw "Unexpected native client bounds $w x $h" }
   if($point.x -lt $mi.rcWork.left -or $point.y -lt $mi.rcWork.top -or ($point.x+$w) -gt $mi.rcWork.right -or ($point.y+$h) -gt $mi.rcWork.bottom){
    throw "Native client extends beyond visible monitor work area: $($point.x),$($point.y) $w x $h; work area $($mi.rcWork.left),$($mi.rcWork.top),$($mi.rcWork.right),$($mi.rcWork.bottom)"
   }
   $bmp=New-Object Drawing.Bitmap($w,$h)
   $g=[Drawing.Graphics]::FromImage($bmp)
   try {
    $g.CopyFromScreen($point.x,$point.y,0,0,$bmp.Size)
    $colors=[System.Collections.Generic.HashSet[int]]::new()
    for($y=4;$y -lt $h;$y+=9){for($x=4;$x -lt $w;$x+=9){[void]$colors.Add($bmp.GetPixel($x,$y).ToArgb())}}
    if($colors.Count -lt 8){throw 'Blank or unpopulated native screenshot'}
    $bmp.Save((Join-Path $out "native-$tag.png"),[Drawing.Imaging.ImageFormat]::Png)
   } finally{$g.Dispose();$bmp.Dispose()}
   # Inspect the actual native application's descendants; do not mistake
   # unrelated browser processes on the hosted runner for our own descendants.
   $processes=@(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name)
   $tree=[System.Collections.Generic.HashSet[int]]::new();[void]$tree.Add($p.Id)
   do {$before=$tree.Count; foreach($proc in $processes){if($tree.Contains([int]$proc.ParentProcessId)){[void]$tree.Add([int]$proc.ProcessId)}}} while($tree.Count -gt $before)
   $names=@($processes|Where-Object{$tree.Contains([int]$_.ProcessId)}|ForEach-Object{$_.Name})
   if($names -match 'msedgewebview2|WebViewHost|chrome|msedge'){throw "Unexpected browser/WebView child process"}
   $modules=@((Get-Process -Id $p.Id).Modules|ForEach-Object{$_.ModuleName})
   if($modules -match 'WebView2Loader|EmbeddedBrowserWebView'){throw 'Unexpected WebView module'}
   if(!$p.WaitForExit(30000)){throw 'Native UI failed to exit'}
   if($p.ExitCode -ne 0 -or !(Select-String -LiteralPath $log -SimpleMatch 'PASS UI readonly fixture bytes unchanged' -Quiet)){throw 'Native UI did not close with intact fixture'}
   $results += [ordered]@{requestedSlintScale=$factor;clientWidth=$w;clientHeight=$h;clientX=$point.x;clientY=$point.y;workArea=@($mi.rcWork.left,$mi.rcWork.top,$mi.rcWork.right,$mi.rcWork.bottom);workAreaContainsClient=$true;pixelColors=$colors.Count;processNames=$names;webviewDescendants=0;webviewModules=0;callbackContract=$true;fixtureUnchanged=$true}
  } finally {
   $p.Refresh()
   if(!$p.HasExited){Stop-Process -Id $p.Id -Force;$p.WaitForExit()}
   if(Test-Path -LiteralPath $err){Get-Content -LiteralPath $err}
  }
 }
 $base=$results[0]; $scaled=$true
 for($i=1;$i -lt $results.Count;$i++){
  $expect=[double]$results[$i].requestedSlintScale
  if([math]::Abs($results[$i].clientWidth/$base.clientWidth-$expect) -gt 0.12 -or [math]::Abs($results[$i].clientHeight/$base.clientHeight-$expect) -gt 0.12){$scaled=$false}
 }
 $report=[ordered]@{syntheticOnly=$true;scope='Native Slint fixture UI callbacks and actual client screenshots; requested Slint scale override, not Windows system DPI or physical keyboard/IME acceptance.';scaleDimensionsVerified=$scaled;results=$results}
 $report|ConvertTo-Json -Depth 7|Set-Content -LiteralPath (Join-Path $out 'report.json') -Encoding utf8
 Get-Content -LiteralPath (Join-Path $out 'report.json')
 if(!$scaled){throw 'Requested Slint scales did not produce matching measured client dimensions'}
} finally {
 $env:SLINT_SCALE_FACTOR=$oldScale
}
