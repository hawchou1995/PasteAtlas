param([ValidateSet('tiny','small','medium')][string]$Preset='tiny')
$ErrorActionPreference='Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'This model/inference smoke test is only allowed on a disposable GitHub-hosted Windows runner.'
}
$exe=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot 'target/release/paste3000-ocr-paddle.exe')).Path
$bin=Split-Path -Parent $exe
$manifest=Get-Content -LiteralPath (Join-Path $PSScriptRoot 'models.json') -Raw | ConvertFrom-Json
$model=@($manifest.models | Where-Object preset -eq $Preset)
if($manifest.schema -ne 1 -or $model.Count -ne 1){throw 'Unexpected trusted manifest'}
$model=$model[0]
$models=Join-Path $bin 'models'
$dest=Join-Path $models $Preset
if(Test-Path -LiteralPath $dest){throw 'Expected fresh model bundle in the CI guest'}
New-Item -ItemType Directory -Path $dest -Force|Out-Null

# CI provisioning only: no auth, no arbitrary URL provided by input, bounded
# downloads from the checked-in official manifest, then exact SHA-256/length check.
# ModelScope may redirect to its CDN; HTTPS final URL is required; no binary executed.
$http=[Net.Http.HttpClient]::new()
$http.Timeout=[TimeSpan]::FromSeconds(90)
try {
    foreach($asset in $model.files){
        if($asset.name -notmatch '^[a-zA-Z0-9_.-]+$' -or $asset.name -in @('.','..') -or
           $asset.sha256 -notmatch '^[a-f0-9]{64}$' -or $asset.size -lt 1 -or $asset.size -gt 104857600 -or
           $asset.url -notlike 'https://www.modelscope.cn/models/mgchao/SnowShotOCR/resolve/master/PP-OCRv6/*'){
            throw 'Invalid pinned asset manifest'
        }
        $tmp=Join-Path $dest ($asset.name+'.partial')
        $final=Join-Path $dest $asset.name
        $cts=[Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds(90))
        $response=$null;$stream=$null;$file=$null
        try {
            $response=$http.GetAsync([Uri]$asset.url,[Net.Http.HttpCompletionOption]::ResponseHeadersRead,$cts.Token).GetAwaiter().GetResult()
            [void]$response.EnsureSuccessStatusCode()
            if($response.RequestMessage.RequestUri.Scheme -ne 'https'){throw 'Model download TLS required'}
            if($null -ne $response.Content.Headers.ContentLength -and $response.Content.Headers.ContentLength -ne $asset.size){throw 'Model content length mismatch'}
            $stream=$response.Content.ReadAsStreamAsync($cts.Token).GetAwaiter().GetResult()
            $file=[IO.File]::Open($tmp,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
            $buf=[byte[]]::new(65536)
            $count=0L
            while(($n=$stream.ReadAsync($buf,0,$buf.Length,$cts.Token).GetAwaiter().GetResult()) -gt 0){
                $count += $n
                if($count -gt $asset.size){throw 'Oversized model response'}
                $file.Write($buf,0,$n)
            }
            if($count -ne $asset.size){throw 'Truncated model response'}
            $file.Dispose();$file=$null
            if((Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash.ToLowerInvariant() -ne $asset.sha256){throw 'Model SHA256 mismatch'}
            [IO.File]::Move($tmp,$final)
        } finally {
            if($file){$file.Dispose()}
            if($stream){$stream.Dispose()}
            if($response){$response.Dispose()}
            $cts.Dispose()
        }
    }
} finally {$http.Dispose()}

# Use only a known generated image, never a clipboard or user file.
Add-Type -AssemblyName System.Drawing
$img=[Drawing.Bitmap]::new(600,200)
$gfx=[Drawing.Graphics]::FromImage($img)
$font=[Drawing.Font]::new('Segoe UI',40,[Drawing.FontStyle]::Regular,[Drawing.GraphicsUnit]::Pixel)
$ms=[IO.MemoryStream]::new()
try {
    $gfx.Clear([Drawing.Color]::White)
    $gfx.DrawString('SAMPLE 42',$font,[Drawing.Brushes]::Black,20,20)
    $gfx.DrawString('NAME BOX',$font,[Drawing.Brushes]::Black,20,95)
    $img.Save($ms,[Drawing.Imaging.ImageFormat]::Png)
    $png=$ms.ToArray()
} finally {$ms.Dispose();$font.Dispose();$gfx.Dispose();$img.Dispose()}

function Run-Worker([byte[]]$Payload){
    $si=[Diagnostics.ProcessStartInfo]::new()
    $si.FileName=$exe
    $si.ArgumentList.Add($Preset)
    $si.UseShellExecute=$false
    $si.CreateNoWindow=$true
    $si.RedirectStandardInput=$true
    $si.RedirectStandardOutput=$true
    $si.RedirectStandardError=$true
    $p=[Diagnostics.Process]::new()
    $p.StartInfo=$si
    $clock=[Diagnostics.Stopwatch]::StartNew()
    $peakPrivate=0L;$peakWorking=0L
    try {
        if(!$p.Start()){throw 'Worker failed to launch'}
        $out=$p.StandardOutput.ReadToEndAsync()
        $err=$p.StandardError.ReadToEndAsync()
        $p.StandardInput.BaseStream.Write($Payload,0,$Payload.Length)
        $p.StandardInput.Close()
        while(!$p.WaitForExit(50)){
            if($clock.Elapsed.TotalSeconds -gt 90){$p.Kill($true);$p.WaitForExit();throw 'Worker timeout'}
            try{
                $p.Refresh()
                $peakPrivate=[Math]::Max($peakPrivate,$p.PrivateMemorySize64)
                $peakWorking=[Math]::Max($peakWorking,$p.WorkingSet64)
            }catch{}
        }
        $json=$out.GetAwaiter().GetResult()
        $errors=$err.GetAwaiter().GetResult()
        if([Text.Encoding]::UTF8.GetByteCount($json) -gt 524289 -or $errors.Length -gt 4096){throw 'Worker output bound exceeded'}
        [pscustomobject]@{exitCode=$p.ExitCode;stdout=$json;elapsedMs=$clock.ElapsedMilliseconds;sampledPeakPrivateBytes=$peakPrivate;sampledPeakWorkingSetBytes=$peakWorking}
    } finally {
        if(!$p.HasExited){$p.Kill($true);$p.WaitForExit()}
        $p.Dispose()
    }
}
$bad=Run-Worker ([byte[]]@(0,1,2))
if($bad.exitCode -eq 0 -or $bad.stdout){throw 'Malformed PNG was accepted'}
$good=Run-Worker $png
if($good.exitCode -ne 0){throw 'Actual preset inference failed'}
$result=$good.stdout|ConvertFrom-Json
if($result.version -ne 1 -or $result.width -ne 600 -or $result.height -ne 200 -or $result.words.Count -lt 2){throw 'Schema/dimensions invalid'}
$normalized=($result.text -replace '\s+',' ').Trim().ToUpperInvariant()
if($normalized -notmatch 'SAMPLE\s*42' -or $normalized -notmatch 'NAME\s*BOX'){throw 'Synthetic text mismatch'}
foreach($word in $result.words){
    if($word.x -lt 0 -or $word.y -lt 0 -or $word.width -le 0 -or $word.height -le 0 -or
       $word.x+$word.width -gt 600.01 -or $word.y+$word.height -gt 200.01 -or
       $word.confidence -lt 0.5 -or $word.confidence -gt 1){throw 'Geometry/confidence bounds invalid'}
}
$report=[ordered]@{preset=$Preset;scope='one synthetic English screenshot; not general OCR quality';assetBytes=($model.files|Measure-Object size -Sum).Sum;verifiedAssets=$model.files.Count;elapsedMs=$good.elapsedMs;sampledPeakPrivateBytes=$good.sampledPeakPrivateBytes;sampledPeakWorkingSetBytes=$good.sampledPeakWorkingSetBytes;result=$result}
$report|ConvertTo-Json -Depth 8|Set-Content -LiteralPath (Join-Path $PSScriptRoot 'guest-model-smoke.json') -Encoding utf8
$report|ConvertTo-Json -Depth 8
