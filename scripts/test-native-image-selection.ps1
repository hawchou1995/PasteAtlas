param([Parameter(Mandatory=$true)][string]$InstallerDirectory,[Parameter(Mandatory=$true)][string]$PackDirectory)
$ErrorActionPreference='Stop'
# Physical pointer and clipboard are intentionally restricted to the disposable guest.
if($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows'){throw 'Disposable Windows guest required'}
if(![Environment]::UserInteractive -or (Get-Process -Id $PID).SessionId -eq 0){throw 'Interactive desktop required'}
if([Threading.Thread]::CurrentThread.GetApartmentState() -ne 'STA'){throw 'STA clipboard test required'}
$qa=Join-Path (Get-Location).Path 'image-selection-native-qa'
New-Item -ItemType Directory -Path $qa -Force | Out-Null
$profile=Join-Path $env:LOCALAPPDATA 'app.pasteatlas.desktop'
if(Test-Path -LiteralPath $profile){throw 'Only a clean synthetic app profile may be used'}
$pack=(Resolve-Path -LiteralPath (Join-Path $PackDirectory 'paste3000-ocr-small.zip')).Path
$source=(Resolve-Path -LiteralPath (Join-Path $PackDirectory 'guest-bilingual-normal.png')).Path
$report=(Resolve-Path -LiteralPath (Join-Path $PackDirectory 'guest-token-geometry-report.json')).Path
function Assert-Hash($path,$sha){if((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -ne $sha){throw "Fixture SHA mismatch: $([IO.Path]::GetFileName($path))"}}
Assert-Hash $pack '87646f6c740bd90319f2be9041b94f8c579fb2f61d8a4035c5b0cd75ea5fde7c'
Assert-Hash $source 'fc71568f175c5bb37c04f930fa50eb3d9a5113124221914969b41a43c9b413e0'
Assert-Hash $report 'ebb4ac5dbe9d237c0724d3de83b68738990358463cce0583e9be147f45143aba'
$parsed=Get-Content -Raw -LiteralPath $report -Encoding UTF8 | ConvertFrom-Json
$fixture=@($parsed | Where-Object {$_.fixture -eq 'normal'})
if($fixture.Count -ne 1){throw 'Expected single source geometry report'}
$geometry=$fixture[0].result
$target=-join (@(0x672c,0x5730,0x4f18,0x5148) | ForEach-Object {[char]$_})
$line=@($geometry.words | Where-Object {$_.text.Contains($target)})
if($line.Count -ne 1){throw 'Expected target in one OCR line'}
$tokens=@($line[0].tokens)
$startIndex=-1
for($i=0;$i -le $tokens.Count-4;$i++){if((($tokens[$i..($i+3)]|ForEach-Object {$_.text}) -join '') -eq $target){$startIndex=$i;break}}
if($startIndex -lt 0){throw 'Target must occupy four verified tokens'}
$first=$tokens[$startIndex];$last=$tokens[$startIndex+3]
function Point-In($token,[double]$fraction){
 $xs=@($token.points|ForEach-Object {[double]$_[0]});$ys=@($token.points|ForEach-Object {[double]$_[1]})
 $left=($xs|Measure-Object -Minimum).Minimum;$right=($xs|Measure-Object -Maximum).Maximum
 $top=($ys|Measure-Object -Minimum).Minimum;$bottom=($ys|Measure-Object -Maximum).Maximum
 return @{x=$left+($right-$left)*$fraction;y=($top+$bottom)/2}
}
$start=Point-In $first 0.25;$end=Point-In $last 0.75
$installers=@(Get-ChildItem -LiteralPath $InstallerDirectory -Filter '*-setup.exe' -File)
if($installers.Count -ne 1){throw 'Expected one candidate installer'}
$installer=Start-Process -FilePath $installers[0].FullName -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
if($installer.ExitCode){throw "Installer exit $($installer.ExitCode)"}
$entries=@(@('HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*','HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*') | ForEach-Object {Get-ItemProperty -Path $_ -ErrorAction SilentlyContinue} | Where-Object DisplayName -eq PasteAtlas)
$version=(Get-Content -Raw package.json|ConvertFrom-Json).version
if($entries.Count -ne 1 -or $entries[0].DisplayVersion -ne $version){throw 'Candidate installer/version mismatch'}
$installDir=(Resolve-Path -LiteralPath ([string]$entries[0].InstallLocation).Trim('"')).Path
$exe=Join-Path $installDir 'PasteAtlas.exe'
$config=Join-Path $profile 'prod\config'
$plugin=Join-Path $profile 'prod\plugins\official-paddle-ocr\small'
New-Item -ItemType Directory -Path $config,$plugin -Force|Out-Null
$settings=@{onboarding=@{completed=$true};appearance=@{language='en-US'};general=@{dockIcon=$false;autoStart=$false;runAsAdmin=$false};shortcuts=@{openClipboard='Alt+C';openPreference='Alt+X';winV=$false};clipboard=@{capture=@{text=$false;html=$false;rtf=$false;image=$true;files=$false;imageOcr=$true;ocrProvider='paddleV6';ocrPlugins=@{native='disabled';paddleX='removed';umiOcr='removed';paddleV6='enabled'}}}}|ConvertTo-Json -Depth 8
[IO.File]::WriteAllText((Join-Path $config 'settings.json'),$settings,[Text.UTF8Encoding]::new($false))
# Seed only the four exact pinned files. This is a fixture, not an installer UI test.
Add-Type -AssemblyName System.IO.Compression.FileSystem
$manifest=Get-Content -LiteralPath 'integrations/ocr-paddle/models.json' -Raw | ConvertFrom-Json
$assets=@(@{name='paste3000-ocr-paddle.exe';sha='ec0472947af20dd87e8002848879368203f1532bc518ee0fe1682264258709d0'})
foreach($f in ($manifest.models|Where-Object preset -eq 'small').files){$assets+=@{name="models/small/$($f.name)";sha=$f.sha256;size=$f.size}}
$archive=[IO.Compression.ZipFile]::OpenRead($pack)
try {
 foreach($a in $assets){
  $entry=$archive.GetEntry($a.name)
  if(!$entry -or $entry.Length -le 0 -or $entry.Length -gt 64MB -or ($a.size -and $entry.Length -ne $a.size)){throw 'Fixture member mismatch'}
  $dest=Join-Path $plugin $a.name
  New-Item -ItemType Directory -Path (Split-Path -Parent $dest) -Force|Out-Null
  [IO.Compression.ZipFileExtensions]::ExtractToFile($entry,$dest)
  Assert-Hash $dest $a.sha
 }
}finally{$archive.Dispose()}
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;
public static class SelectionGuestInput {
 [DllImport("user32.dll")] public static extern IntPtr SetThreadDpiAwarenessContext(IntPtr value);
 [DllImport("user32.dll")] public static extern bool SetCursorPos(int x,int y);
 [DllImport("user32.dll")] public static extern void mouse_event(uint flags,uint dx,uint dy,uint data,UIntPtr info);
 [DllImport("user32.dll")] public static extern void keybd_event(byte key,byte scan,uint flags,UIntPtr info);
 [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
 [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr hwnd,out uint pid);
 [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr hwnd,uint flags);
 [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X; public int Y; }
 public static uint OwnerAt(int x,int y) {uint pid; GetWindowThreadProcessId(GetAncestor(WindowFromPoint(new POINT{X=x,Y=y}),2),out pid);return pid;}
 public static void Key(byte key,bool down) { keybd_event(key,0,down?0u:2u,UIntPtr.Zero); }
 public static void Mouse(bool down) { mouse_event(down?2u:4u,0,0,0,UIntPtr.Zero); }
}
"@
[void][SelectionGuestInput]::SetThreadDpiAwarenessContext([IntPtr](-4))
function Wait-For([scriptblock]$f,[string]$label,[int]$seconds=60){
 $sw=[Diagnostics.Stopwatch]::StartNew()
 do {try{$found=&$f;if($found){return $found}}catch [Windows.Automation.ElementNotAvailableException]{};Start-Sleep -Milliseconds 250}while($sw.Elapsed.TotalSeconds -lt $seconds)
 throw "Timed out: $label"
}
function Find-UI($root,[string]$name,$kind){
 $cond=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,$name)
 $els=@($root.FindAll([Windows.Automation.TreeScope]::Descendants,$cond))
 $found=@($els|Where-Object {$_.Current.IsEnabled -and !$_.Current.IsOffscreen -and ($null -eq $kind -or $_.Current.ControlType -eq $kind)})
 if($found.Count -eq 1){return $found[0]}
}
function Invoke-Button($root,[string]$name){
 $el=Wait-For {Find-UI $root $name ([Windows.Automation.ControlType]::Button)} "button $name"
 $pattern=$el.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern)
 $pattern.Invoke()
}
function Click-GuestButton($dialog,[string]$name){
 $el=Wait-For {Find-UI $dialog $name ([Windows.Automation.ControlType]::Button)} "dialog button $name"
 $r=$el.Current.BoundingRectangle
 $dr=$dialog.Current.BoundingRectangle
 $x=[int]($r.Left+$r.Width/2);$y=[int]($r.Top+$r.Height/2)
 if($r.IsEmpty -or !$dr.Contains($x,$y) -or !$root.Current.BoundingRectangle.Contains($x,$y) -or [SelectionGuestInput]::OwnerAt($x,$y) -ne $main.Id){throw "Invalid button hit-test: $name"}
 Write-Host "Physically click verified dialog button: $name"
 if(![SelectionGuestInput]::SetCursorPos($x,$y)){throw "Could not position pointer: $name"}
 [SelectionGuestInput]::Mouse($true)
 try{Start-Sleep -Milliseconds 60}finally{[SelectionGuestInput]::Mouse($false)}
}
function Screenshot([string]$name){
 $bounds=[Windows.Forms.SystemInformation]::VirtualScreen
 $bmp=[Drawing.Bitmap]::new($bounds.Width,$bounds.Height)
 $gfx=[Drawing.Graphics]::FromImage($bmp)
 try{$gfx.CopyFromScreen($bounds.X,$bounds.Y,0,0,$bounds.Size);$bmp.Save((Join-Path $qa $name),[Drawing.Imaging.ImageFormat]::Png)}finally{$gfx.Dispose();$bmp.Dispose()}
}
$root=$null
$main=Start-Process -FilePath $exe -WindowStyle Hidden -PassThru
try {
 [void](Wait-For { $logs=Get-ChildItem -LiteralPath $profile -Filter '*.log' -File -Recurse -ErrorAction SilentlyContinue; @($logs|Where-Object {Select-String -LiteralPath $_.FullName -SimpleMatch 'clipboard watcher started' -Quiet}).Count -gt 0 } 'clipboard watcher')
 $image=[Drawing.Image]::FromFile($source)
 try {[Windows.Forms.Clipboard]::SetImage($image)} finally {$image.Dispose()}
 $originRoot=Join-Path $profile 'prod\resources\clipboard-images\origin'
 $origin=Wait-For {
  if(Test-Path -LiteralPath $originRoot){$images=@(Get-ChildItem -LiteralPath $originRoot -Filter '*.png' -File -Recurse);if($images.Count -eq 1){return $images[0]}}
 } 'captured synthetic image'
 $before=(Get-FileHash -LiteralPath $origin.FullName -Algorithm SHA256).Hash
 # Open via the app's actual global shortcut.
 [SelectionGuestInput]::Key(0x12,$true);[SelectionGuestInput]::Key(0x43,$true);[SelectionGuestInput]::Key(0x43,$false);[SelectionGuestInput]::Key(0x12,$false)
 $root=Wait-For {
  $pidCond=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ProcessIdProperty,$main.Id)
  $windows=@([Windows.Automation.AutomationElement]::RootElement.FindAll([Windows.Automation.TreeScope]::Children,$pidCond) | Where-Object {$_.Current.Name -eq 'Paste3000' -and !$_.Current.IsOffscreen})
  if($windows.Count -eq 1){return $windows[0]}
 } 'visible Paste3000 clipboard window'
 Invoke-Button $root 'Select text on image'
 $dialog=Wait-For {Find-UI $root 'Select text on image' ([Windows.Automation.ControlType]::Window)} 'unique image selection dialog'
 [void](Wait-For {Find-UI $dialog 'Select all' ([Windows.Automation.ControlType]::Button)} 'OCR completed and image ready' 100)
 $canvas=Wait-For {
  # The rendered source image and SVG text overlay have the same accessible
  # name. Only accept them as one target when their actual screen bounds agree.
  $cond=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,'Select text on image')
  $images=@($dialog.FindAll([Windows.Automation.TreeScope]::Descendants,$cond) | Where-Object {$_.Current.ControlType -eq [Windows.Automation.ControlType]::Image -and !$_.Current.IsOffscreen})
  if($images.Count -eq 1){return $images[0]}
  if($images.Count -eq 2){
    $a=$images[0].Current.BoundingRectangle;$b=$images[1].Current.BoundingRectangle
    if([Math]::Abs($a.Left-$b.Left) -le 1 -and [Math]::Abs($a.Top-$b.Top) -le 1 -and [Math]::Abs($a.Width-$b.Width) -le 1 -and [Math]::Abs($a.Height-$b.Height) -le 1){return $images[0]}
    Write-Host "Image/overlay bounds differ: $a vs $b"
  }
 } 'actual preview image accessible bounds'
 $rect=$canvas.Current.BoundingRectangle
 if($rect.Width -lt 150 -or $rect.Height -lt 20 -or [Math]::Abs($rect.Width/$rect.Height-$geometry.width/$geometry.height) -gt 0.35){throw 'Preview bounds do not match source aspect ratio'}
 $sx=[int]($rect.Left+$start.x*$rect.Width/$geometry.width)
 $sy=[int]($rect.Top+$start.y*$rect.Height/$geometry.height)
 $ex=[int]($rect.Left+$end.x*$rect.Width/$geometry.width)
 $ey=[int]($rect.Top+$end.y*$rect.Height/$geometry.height)
 # WebView may use a descendant process; require both hit-tested root windows
 # to belong to the verified test process before the physical drag.
 $windowRect=$root.Current.BoundingRectangle
 if(!$windowRect.Contains($sx,$sy) -or !$windowRect.Contains($ex,$ey) -or [SelectionGuestInput]::OwnerAt($sx,$sy) -ne $main.Id -or [SelectionGuestInput]::OwnerAt($ex,$ey) -ne $main.Id){throw 'Pointer would leave the verified window'}
 [void][SelectionGuestInput]::SetCursorPos($sx,$sy)
 [SelectionGuestInput]::Mouse($true)
 try{for($i=1;$i -le 12;$i++){[void][SelectionGuestInput]::SetCursorPos([int]($sx+($ex-$sx)*$i/12),[int]($sy+($ey-$sy)*$i/12));Start-Sleep -Milliseconds 30}}finally{[SelectionGuestInput]::Mouse($false)}
 [void](Wait-For {Find-UI $dialog 'Selected 4 characters' ([Windows.Automation.ControlType]::Text)} 'exact four-character selection' 10)
 Screenshot 'selected-substring.png'
 # Copy may dismiss the dialog synchronously and invalidate its UIA element.
 # Verify annotation before copying; click only the uniquely identified button
 # within the verified app window rather than invoking a stale UIA element.
 Click-GuestButton $dialog 'Highlight'
 [void](Wait-For {Find-UI $dialog 'Undo mark' ([Windows.Automation.ControlType]::Button)} 'highlight created; undo enabled' 15)
 Screenshot 'highlight.png'
 Click-GuestButton $dialog 'Undo mark'
 [void](Wait-For {
  $currentDialog=Find-UI $root 'Select text on image' ([Windows.Automation.ControlType]::Window)
  if($currentDialog){
   $cond=[Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::NameProperty,'Undo mark')
   $buttons=@($currentDialog.FindAll([Windows.Automation.TreeScope]::Descendants,$cond)|Where-Object {$_.Current.ControlType -eq [Windows.Automation.ControlType]::Button -and !$_.Current.IsOffscreen})
   $buttons.Count -eq 1 -and !$buttons[0].Current.IsEnabled
  }
 } 'dialog remains open; undo disabled' 15)
 Screenshot 'undo.png'
 $dialog=Wait-For {Find-UI $root 'Select text on image' ([Windows.Automation.ControlType]::Window)} 'selection dialog after undo'
 [void](Wait-For {Find-UI $dialog 'Selected 4 characters' ([Windows.Automation.ControlType]::Text)} 'four characters retained after undo' 10)
 Click-GuestButton $dialog 'Copy'
 [void](Wait-For {[Windows.Forms.Clipboard]::ContainsText() -and [Windows.Forms.Clipboard]::GetText() -ceq $target} 'clipboard equals exact Chinese substring' 15)
 Screenshot 'copied-substring.png'
 $after=(Get-FileHash -LiteralPath $origin.FullName -Algorithm SHA256).Hash
 if($before -ne $after){throw 'Original saved image changed after annotation undo'}
 @{passed=$true;copy=[Windows.Forms.Clipboard]::GetText();sourceBefore=$before;sourceAfter=$after;sourceWidth=$geometry.width;sourceHeight=$geometry.height;scope='Actual installed Tauri app, synthetic guest clipboard, verified pre-seeded token pack; not installer plugin UI or Slint native parity'}|ConvertTo-Json|Set-Content -LiteralPath (Join-Path $qa 'results.json') -Encoding UTF8
 Write-Host 'PASS: actual installed app substring clipboard and source integrity'
}catch{
 Screenshot 'failure.png'
 if($root){$root.FindAll([Windows.Automation.TreeScope]::Descendants,[Windows.Automation.Condition]::TrueCondition)|ForEach-Object { "$($_.Current.ControlType.ProgrammaticName) $($_.Current.Name) $($_.Current.BoundingRectangle)" }|Set-Content -LiteralPath (Join-Path $qa 'uia.txt') -Encoding UTF8}
 throw
}finally{$main.Refresh();if(!$main.HasExited){Stop-Process -Id $main.Id -Force;$main.WaitForExit()}}
