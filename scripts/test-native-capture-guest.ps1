param([Parameter(Mandatory=$true)][string]$Exe)
$ErrorActionPreference='Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') { throw 'Disposable GitHub-hosted Windows guest only.' }
if (![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0) { throw 'Interactive guest session required.' }
. (Join-Path $PSScriptRoot 'native-capture-diagnostics.ps1')
. (Join-Path $PSScriptRoot 'native-interaction-contract.ps1')
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class NativeCaptureWindow {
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
[NativeCaptureWindow]::SetProcessDPIAware() | Out-Null

function Assert-Number($value,[string]$name){
 if ($value -is [bool] -or $value -isnot [ValueType]) { throw "Invalid numeric field $name" }
 $d=[double]$value
 if ([double]::IsNaN($d) -or [double]::IsInfinity($d) -or $d -lt 0) { throw "Invalid numeric field $name" }
 return $d
}
function Assert-ExactInt($value,[int]$expected,[string]$name){
 $d=Assert-Number $value $name
 if ($d -ne $expected -or [math]::Floor($d) -ne $d) { throw "Unexpected contract count $name" }
 return [int]$d
}
function Get-Tree([int]$root,[object[]]$all){
 $tree=[Collections.Generic.HashSet[int]]::new(); [void]$tree.Add($root)
 do {
  $before=$tree.Count
  foreach($item in $all){ if($tree.Contains([int]$item.ParentProcessId)){[void]$tree.Add([int]$item.ProcessId)} }
 } while($tree.Count -gt $before)
 # Keep the set intact when the native process has no children.
 return ,$tree
}
function Assert-TreeClean([int]$rootId){
 $all=@(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name)
 $tree=Get-Tree $rootId $all
 $procs=@($all | Where-Object { $tree.Contains([int]$_.ProcessId) })
 if ($procs.Count -eq 0) { throw 'Missing process tree' }
 foreach($item in $procs){
  if ($item.Name -match 'msedgewebview2|WebViewHost|chrome|msedge') { throw 'Unexpected browser descendant process' }
  $child=Get-Process -Id ([int]$item.ProcessId) -ErrorAction Stop
  foreach($m in $child.Modules){ if ($m.ModuleName -match 'WebView2Loader|EmbeddedBrowserWebView') { throw 'Unexpected WebView2 module' } }
 }
}
function Wait-Ready($proc,[string]$logPath,[string]$marker='^M2_SCREENSHOT_READY$'){
 $sw=[Diagnostics.Stopwatch]::StartNew()
 do {
  Start-Sleep -Milliseconds 100
  $proc.Refresh()
  if ($proc.HasExited) { throw 'Guest exited before screenshot ready' }
  if ((Test-Path -LiteralPath $logPath) -and (Select-String -LiteralPath $logPath -Pattern $marker -Quiet)) { return }
 } while ($sw.Elapsed.TotalSeconds -lt 180)
 throw 'Guest screenshot ready timeout'
}
function Assert-Contract([string]$logPath,[int]$index,[string]$mode,$collected){
 if (@(Select-String -LiteralPath $logPath -Pattern '^M2_SCREENSHOT_READY$').Count -ne 1) { throw 'Missing screenshot ready marker' }
 if (@(Select-String -LiteralPath $logPath -Pattern '^M2_PASS$').Count -ne 1) { throw 'Missing single M2_PASS marker' }
 $lines=@(Select-String -LiteralPath $logPath -Pattern '^M2_SAMPLE ' | ForEach-Object { $_.Line })
 if ($lines.Count -ne 3) { throw 'Sample count mismatch' }
 for($round=0;$round -lt 3;$round++){
  try { $obj=($lines[$round].Substring(10) | ConvertFrom-Json) } catch { throw 'Invalid sample JSON' }
  foreach($key in @('round','readyMs','firstFrameMs','ftsMs','events','refreshes','inserted','dedup','filtered')){
   if ($obj.PSObject.Properties.Name -notcontains $key) { throw 'Missing sample contract field' }
  }
  [void](Assert-ExactInt $obj.round $round 'round')
  [void](Assert-Number $obj.readyMs 'readyMs')
  [void](Assert-Number $obj.firstFrameMs 'firstFrameMs')
  if ($obj.ftsMs -isnot [Array] -or $obj.ftsMs.Length -ne 10) { throw 'Unexpected FTS sample length' }
  foreach($ms in $obj.ftsMs){ [void](Assert-Number $ms 'ftsMs') }
  [void](Assert-ExactInt $obj.events 3 'events')
  [void](Assert-ExactInt $obj.refreshes 3 'refreshes')
  [void](Assert-ExactInt $obj.inserted 2 'inserted')
  [void](Assert-ExactInt $obj.dedup 1 'dedup')
  [void](Assert-ExactInt $obj.filtered 1 'filtered')
  $row=[ordered]@{processIndex=$index;mode=$mode}
  [void](Assert-Number $obj.fixtureMs 'fixtureMs')
  foreach($key in @('round','readyMs','firstFrameMs','fixtureMs','ftsMs','events','refreshes','inserted','dedup','filtered')) { $row[$key]=$obj.$key }
  $collected.Add($row)
 }
}
function Assert-Screenshot($proc,[string]$pngPath){
 $hwnd=$proc.MainWindowHandle
 if ($hwnd -eq [IntPtr]::Zero -or ![NativeCaptureWindow]::IsWindowVisible($hwnd)) { throw 'Missing visible native window' }
 $monitor=[NativeCaptureWindow]::MonitorFromWindow($hwnd,2)
 if ($monitor -eq [IntPtr]::Zero) { throw 'Missing native window monitor' }
 $mi=New-Object NativeCaptureWindow+MONITORINFO
 $mi.cbSize=[Runtime.InteropServices.Marshal]::SizeOf($mi)
 if (![NativeCaptureWindow]::GetMonitorInfo($monitor,[ref]$mi)) { throw 'Cannot obtain monitor work area' }
 if (![NativeCaptureWindow]::SetWindowPos($hwnd,[IntPtr]::Zero,$mi.rcWork.left,$mi.rcWork.top,0,0,0x15)) { throw 'Cannot position native window' }
 [NativeCaptureWindow]::SetForegroundWindow($hwnd) | Out-Null
 Start-Sleep -Milliseconds 300
 if ([NativeCaptureWindow]::GetForegroundWindow() -ne $hwnd) { throw 'Cannot verify unobscured foreground window' }
 $rect=New-Object NativeCaptureWindow+RECT
 $point=New-Object NativeCaptureWindow+POINT
 if (![NativeCaptureWindow]::GetClientRect($hwnd,[ref]$rect) -or ![NativeCaptureWindow]::ClientToScreen($hwnd,[ref]$point)) { throw 'Cannot obtain client bounds' }
 $w=$rect.right-$rect.left; $h=$rect.bottom-$rect.top
 if ($w -lt 300 -or $h -lt 300) { throw 'Unexpected native client bounds' }
 if ($point.x -lt $mi.rcWork.left -or $point.y -lt $mi.rcWork.top -or ($point.x+$w) -gt $mi.rcWork.right -or ($point.y+$h) -gt $mi.rcWork.bottom){throw 'Native client extends beyond visible work area'}
 $bmp=New-Object Drawing.Bitmap($w,$h)
 $g=[Drawing.Graphics]::FromImage($bmp)
 try {
  $g.CopyFromScreen($point.x,$point.y,0,0,$bmp.Size)
  $colors=[Collections.Generic.HashSet[int]]::new()
  $editorShot=[IO.Path]::GetFileName($pngPath) -eq 'editor.png'
  $step=if($editorShot){2}else{9}
  for($y=4;$y -lt $h;$y+=$step){for($x=4;$x -lt $w;$x+=$step){[void]$colors.Add($bmp.GetPixel($x,$y).ToArgb())}}
  # A stock EDIT can use monochrome system glyphs. Its exact text was checked by Win32.
  if($colors.Count -lt 2 -or (!$editorShot -and $colors.Count -lt 8)){throw 'Blank or unpopulated native screenshot'}
  $bmp.Save($pngPath,[Drawing.Imaging.ImageFormat]::Png)
 } finally { $g.Dispose(); $bmp.Dispose() }
 return [ordered]@{clientWidth=$w;clientHeight=$h;clientX=$point.x;clientY=$point.y;workArea=@($mi.rcWork.left,$mi.rcWork.top,$mi.rcWork.right,$mi.rcWork.bottom);workAreaContainsClient=$true;foregroundVerified=$true;clientOnly=$true;pixelColors=$colors.Count;path=[IO.Path]::GetFileName($pngPath)}
}
function Measure-Soak($proc){
 $sw=[Diagnostics.Stopwatch]::StartNew()
 $series=[Collections.Generic.List[object]]::new()
 $names=[Collections.Generic.HashSet[string]]::new()
 $peakPrivate=[int64]0; $minPrivate=[int64]::MaxValue; $sumPrivate=[double]0
 $peakCpu=[double]0; $firstCpu=$null; $lastCpu=$null; $peakProcs=0
 do {
  $proc.Refresh()
  if ($proc.HasExited) { throw 'Soak process exited before 5-minute window' }
  $all=@(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId,Name)
  $tree=Get-Tree ([int]$proc.Id) $all
  $private=[int64]0; $cpu=[double]0; $count=0
  foreach($item in ($all | Where-Object { $tree.Contains([int]$_.ProcessId) })){
   [void]$names.Add([string]$item.Name)
   if ($item.Name -match 'msedgewebview2|WebViewHost|chrome|msedge') { throw 'Unexpected browser descendant process' }
   $child=Get-Process -Id ([int]$item.ProcessId) -ErrorAction Stop
   foreach($m in $child.Modules){ if ($m.ModuleName -match 'WebView2Loader|EmbeddedBrowserWebView') { throw 'Unexpected WebView2 module' } }
   $private += [int64]$child.PrivateMemorySize64
   $cpu += [double]$child.CPU
   $count++
  }
  if ($count -eq 0) { throw 'Missing process tree' }
  $elapsed=$sw.Elapsed.TotalSeconds
  $series.Add([ordered]@{elapsedSec=[math]::Round($elapsed,3);privateBytes=$private;cpuSeconds=[math]::Round($cpu,3);processCount=$count})
  if ($private -gt $peakPrivate){$peakPrivate=$private}
  if ($private -lt $minPrivate){$minPrivate=$private}
  $sumPrivate += $private
  if ($cpu -gt $peakCpu){$peakCpu=$cpu}
  if ($null -eq $firstCpu){$firstCpu=$cpu}
  $lastCpu=$cpu
  if ($count -gt $peakProcs){$peakProcs=$count}
  $pause=5.0-($sw.Elapsed.TotalSeconds-$elapsed)
  if ($pause -gt 0) { Start-Sleep -Milliseconds ([int][math]::Ceiling($pause*1000)) }
 } while ($sw.Elapsed.TotalSeconds -lt 300)
 $actual=[math]::Round($sw.Elapsed.TotalSeconds,3)
 if ($actual -lt 295 -or $actual -gt 315 -or $series.Count -lt 55) { throw 'Unexpected soak sampling duration' }
 return [ordered]@{
  targetSec=300;elapsedSec=$actual;sampleCount=$series.Count;intervalSec=5
  privateBytesPeak=$peakPrivate;privateBytesMin=$minPrivate;privateBytesAvg=[int64]($sumPrivate/$series.Count)
  cpuSecondsCumulative=[math]::Round($lastCpu,3);cpuSecondsDelta=[math]::Round(($lastCpu-$firstCpu),3)
  treeProcessCountPeak=$peakProcs;treeProcessNames=@($names | Sort-Object)
  webviewDescendants=0;webviewModules=0;series=$series.ToArray()
 }
}
function Stop-StartedTrees($started){
 $all=@(Get-CimInstance Win32_Process | Select-Object ProcessId,ParentProcessId)
 foreach($proc in $started){
  $proc.Refresh()
  if ($proc.HasExited) { continue }
  $tree=Get-Tree ([int]$proc.Id) $all
  foreach($id in $tree){ if($id -ne [int]$proc.Id){ Stop-Process -Id $id -Force -ErrorAction SilentlyContinue } }
  Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue
  $proc.WaitForExit(5000) | Out-Null
 }
}

$exePath=(Resolve-Path -LiteralPath $Exe).Path
$out=Join-Path $env:RUNNER_TEMP 'paste3000-native-capture-report'
$logs=Join-Path $env:RUNNER_TEMP 'paste3000-native-capture-logs'
if ((Test-Path -LiteralPath $out) -or (Test-Path -LiteralPath $logs)) { throw 'Capture report or log directory already exists.' }
New-Item -ItemType Directory -Path $out,$logs | Out-Null
$started=[Collections.Generic.List[object]]::new()
$samples=[Collections.Generic.List[object]]::new()
$stage='init'
try {
 $log=Join-Path $logs 'editor.out'
 $err=Join-Path $logs 'editor.err'
 $stage='interaction-start'
 $p=Start-Process -FilePath $exePath -ArgumentList '--guest-interaction' -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError $err
 $started.Add($p)
 $stage='interaction-ready'
 Wait-Ready $p $log '^M2_EDITOR_READY$'
 $stage='interaction-screenshot'
 $editorShot=Assert-Screenshot $p (Join-Path $logs 'editor.png')
 Assert-TreeClean ([int]$p.Id)
 $stage='interaction-exit'
 if (!$p.WaitForExit(20000)) { throw 'Interaction exit timeout' }
 if ($p.ExitCode -ne 0) { throw 'Interaction nonzero exit' }
 $stage='interaction-contract'
 $interaction=Read-Interaction @(Get-Content -LiteralPath $log)
 $interaction.screenshot=$editorShot
 Write-Output 'M2_INTERACTION_OK cycles=30 existing=15 formats=4'
 for($i=1;$i -le 5;$i++){
  $soak=($i -eq 5)
  $mode=if($soak){'--guest-capture-soak'}else{'--guest-capture'}
  $log=Join-Path $logs "guest-$i.out"
  $err=Join-Path $logs "guest-$i.err"
  $stage="process-$i-start"
  $p=Start-Process -FilePath $exePath -ArgumentList $mode -WindowStyle Hidden -PassThru -RedirectStandardOutput $log -RedirectStandardError $err
  $started.Add($p)
  $stage="process-$i-ready"
  Wait-Ready $p $log
  if (-not $soak) {
   $stage="process-$i-tree"
   Assert-TreeClean ([int]$p.Id)
   $stage="process-$i-exit"
   if (-not $p.WaitForExit(20000)) { throw 'Capture process exit timeout' }
   if ($p.ExitCode -ne 0) { throw 'Capture process nonzero exit' }
  } else {
   $stage='soak-screenshot'
   $shot=Assert-Screenshot $p (Join-Path $logs 'capture.png')
   $stage='soak-sample'
   $resource=Measure-Soak $p
   $stage='soak-exit'
   if (-not $p.WaitForExit(60000)) { throw 'Soak process exit timeout' }
   if ($p.ExitCode -ne 0) { throw 'Soak process nonzero exit' }
  }
  $stage="process-$i-contract"
  Assert-Contract $log $i $mode $samples
 }
 $stage='report'
 if ($samples.Count -ne 15) { throw 'Total sample count mismatch' }
 Move-Item -LiteralPath (Join-Path $logs 'capture.png') -Destination (Join-Path $out 'capture.png')
 Move-Item -LiteralPath (Join-Path $logs 'editor.png') -Destination (Join-Path $out 'editor.png')
 $report=[ordered]@{
  syntheticOnly=$true
  scope='Guest-only synthetic capture, Slint activation, native EDIT and structured format receiver.'
  interaction=$interaction
  pass=$true;processes=5;samples=$samples.ToArray()
  sampleContract='round 0/1/2; readyMs,firstFrameMs,ftsMs[10]; events=3,refreshes=3,inserted=2,dedup=1,filtered=1'
  resource=$resource;screenshot=$shot
  summary=[ordered]@{processes=5;rawSamples=$samples.Count;passes=5;webviewDescendants=0;webviewModules=0;soakElapsedSec=$resource.elapsedSec;soakSampleCount=$resource.sampleCount;privateBytesPeak=$resource.privateBytesPeak;cpuSecondsDelta=$resource.cpuSecondsDelta;screenshotColors=$shot.pixelColors}
 }
 $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath (Join-Path $out 'capture.json') -Encoding utf8
 Write-Output "M2_CAPTURE_PASS processes=5 samples=$($samples.Count) soakSec=$($resource.elapsedSec) soakSamples=$($resource.sampleCount) peakPrivateBytes=$($resource.privateBytesPeak) cpuSecondsDelta=$($resource.cpuSecondsDelta) screenshotColors=$($shot.pixelColors)"
} catch {
 $failure=$_
 $exitCode=if ($null -ne $p -and $p.HasExited) { $p.ExitCode }
 Write-CaptureFailure (Join-Path $out 'failure.json') $stage $samples.Count $failure $err $exitCode
 throw 'Native capture guest validation failed. See M2_CAPTURE_FAIL and failure.json.'
} finally {
 Stop-StartedTrees $started
}
