param([Parameter(Mandatory=$true)][ValidateSet('normal','compact')][string]$Fixture)
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {throw 'Disposable runner only'}
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null=[Windows.Storage.StorageFile,Windows.Storage,ContentType=WindowsRuntime]
$null=[Windows.Storage.FileAccessMode,Windows.Storage,ContentType=WindowsRuntime]
$null=[Windows.Storage.Streams.IRandomAccessStream,Windows.Storage.Streams,ContentType=WindowsRuntime]
$null=[Windows.Graphics.Imaging.BitmapDecoder,Windows.Graphics.Imaging,ContentType=WindowsRuntime]
$null=[Windows.Graphics.Imaging.SoftwareBitmap,Windows.Graphics.Imaging,ContentType=WindowsRuntime]
$null=[Windows.Graphics.Imaging.BitmapPixelFormat,Windows.Graphics.Imaging,ContentType=WindowsRuntime]
$null=[Windows.Media.Ocr.OcrEngine,Windows.Foundation,ContentType=WindowsRuntime]
$null=[Windows.Media.Ocr.OcrResult,Windows.Foundation,ContentType=WindowsRuntime]
$null=[Windows.Globalization.Language,Windows.Globalization,ContentType=WindowsRuntime]
$lang=[Windows.Globalization.Language]::new('zh-Hans')
if(![Windows.Media.Ocr.OcrEngine]::IsLanguageSupported($lang)){
    @{status='language-unavailable';language='zh-Hans'} | ConvertTo-Json -Compress
    exit 0
}
$asTask=[System.WindowsRuntimeSystemExtensions].GetMethods()|Where-Object{
    $_.Name -eq 'AsTask' -and $_.IsGenericMethod -and $_.GetParameters().Count -eq 1 -and
    $_.GetGenericArguments().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq ('IAsyncOperation' + [char]96 + '1')
}|Select-Object -First 1
if(!$asTask){throw 'WinRT AsTask unavailable'}
function Await-Operation($operation,[Type]$resultType){
    $task=$asTask.MakeGenericMethod($resultType).Invoke($null,@($operation))
    if(!$task.Wait(20000)){throw 'WinRT timeout'}
    $task.Result
}
$clock=[Diagnostics.Stopwatch]::StartNew()
$file=Await-Operation ([Windows.Storage.StorageFile]::GetFileFromPathAsync((Join-Path $PSScriptRoot "guest-bilingual-$Fixture.png"))) ([Windows.Storage.StorageFile])
$stream=Await-Operation ($file.OpenAsync([Windows.Storage.FileAccessMode]::Read)) ([Windows.Storage.Streams.IRandomAccessStream])
$bitmap=$null
try{
    $decoder=Await-Operation ([Windows.Graphics.Imaging.BitmapDecoder]::CreateAsync($stream)) ([Windows.Graphics.Imaging.BitmapDecoder])
    $bitmap=Await-Operation ($decoder.GetSoftwareBitmapAsync()) ([Windows.Graphics.Imaging.SoftwareBitmap])
    $engine=[Windows.Media.Ocr.OcrEngine]::TryCreateFromLanguage($lang)
    if(!$engine){throw 'WinRT engine could not be created'}
    $r=Await-Operation ($engine.RecognizeAsync($bitmap)) ([Windows.Media.Ocr.OcrResult])
    $p=[Diagnostics.Process]::GetCurrentProcess()
    [ordered]@{status='ok';language=$lang.LanguageTag;text=($r.Lines|ForEach-Object{$_.Text}) -join "`n";elapsedMs=$clock.ElapsedMilliseconds;peakWorkingSetBytes=$p.PeakWorkingSet64} | ConvertTo-Json -Compress
}finally{if($bitmap){$bitmap.Dispose()};$stream.Dispose()}
