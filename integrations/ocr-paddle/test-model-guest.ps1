param([ValidateSet('tiny','small','medium')][string]$Preset='tiny',[switch]$Bilingual,[switch]$ExistingVerifiedPack,[switch]$Documents,[switch]$TokenGeometry)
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
if(!$ExistingVerifiedPack){
if(Test-Path -LiteralPath $dest){throw 'Expected fresh model bundle in the CI guest'}
New-Item -ItemType Directory -Path $dest -Force|Out-Null

# CI provisioning only. The public Snow Shot v1.9.6 portable release contains
# the exact pinned small bundle, independently listed in the release manifest:
# https://github.com/mg-chao/snow-shot/releases/download/v1.9.6_snow-shot/snow-shot-1.9.6-windows-x64-portable.manifest.json
# Download only inside the disposable runner. Never run or extract the app.
# Tiny and medium have no independently verified equivalent release archive.
$http=[Net.Http.HttpClient]::new()
$http.Timeout=[TimeSpan]::FromSeconds(180)
function Copy-VerifiedStream($stream,[string]$target,[long]$size,[string]$sha,$token){
    $tmp=$target+'.partial'
    $file=$null
    try {
        $file=[IO.File]::Open($tmp,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None)
        $buf=[byte[]]::new(65536)
        $count=0L
        while(($n=$stream.ReadAsync($buf,0,$buf.Length,$token).GetAwaiter().GetResult()) -gt 0){
            $count += $n
            if($count -gt $size){throw 'Oversized source'}
            $file.Write($buf,0,$n)
        }
        if($count -ne $size){throw 'Truncated source'}
        $file.Dispose();$file=$null
        if((Get-FileHash -LiteralPath $tmp -Algorithm SHA256).Hash.ToLowerInvariant() -ne $sha){throw 'Source SHA256 mismatch'}
        [IO.File]::Move($tmp,$target)
    } finally {
        if($file){$file.Dispose()}
        if(Test-Path -LiteralPath $tmp){Remove-Item -LiteralPath $tmp}
    }
}
function Save-VerifiedDownload([string]$url,[string]$target,[long]$size,[string]$sha){
    $cts=[Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds(180))
    $response=$null;$stream=$null
    try {
        $response=$http.GetAsync([Uri]$url,[Net.Http.HttpCompletionOption]::ResponseHeadersRead,$cts.Token).GetAwaiter().GetResult()
        [void]$response.EnsureSuccessStatusCode()
        if($response.RequestMessage.RequestUri.Scheme -ne 'https'){throw 'Model download TLS required'}
        if($null -ne $response.Content.Headers.ContentLength -and $response.Content.Headers.ContentLength -ne $size){throw 'Source content length mismatch'}
        $stream=$response.Content.ReadAsStreamAsync($cts.Token).GetAwaiter().GetResult()
        Copy-VerifiedStream $stream $target $size $sha $cts.Token
    } finally {
        if($stream){$stream.Dispose()}
        if($response){$response.Dispose()}
        $cts.Dispose()
    }
}
try {
    $archive=$null;$bundle=$null
    try {
        if($Preset -eq 'small'){
            $archive=Join-Path $env:RUNNER_TEMP ('snow-shot-1.9.6-ocr-source-'+[Guid]::NewGuid()+'.zip')
            $url='https://github.com/mg-chao/snow-shot/releases/download/v1.9.6_snow-shot/snow-shot-1.9.6-windows-x64-portable.zip'
            Save-VerifiedDownload $url $archive 80341848 'f04d75befb98c6fb93eb902c0a57fad1871518d38fd976fe73d22b57e10bac56'
            Add-Type -AssemblyName System.IO.Compression
            Add-Type -AssemblyName System.IO.Compression.FileSystem
            $bundle=[IO.Compression.ZipFile]::OpenRead($archive)
        }
        foreach($asset in $model.files){
            if($asset.name -notmatch '^[a-zA-Z0-9_.-]+$' -or $asset.name -in @('.','..') -or
               $asset.sha256 -notmatch '^[a-f0-9]{64}$' -or $asset.size -lt 1 -or $asset.size -gt 104857600 -or
               $asset.url -notlike 'https://www.modelscope.cn/models/mgchao/SnowShotOCR/resolve/master/PP-OCRv6/*'){
                throw 'Invalid pinned asset manifest'
            }
            $final=Join-Path $dest $asset.name
            if($bundle){
                $name='bin/assets/ocr/models/ppocrv6-small-463ea9f/'+$asset.name
                $entries=@($bundle.Entries | Where-Object FullName -ceq $name)
                if($entries.Count -ne 1 -or $entries[0].Length -ne $asset.size){throw 'Exact release model entry missing or invalid'}
                $stream=$entries[0].Open()
                $cts=[Threading.CancellationTokenSource]::new([TimeSpan]::FromSeconds(60))
                try{Copy-VerifiedStream $stream $final $asset.size $asset.sha256 $cts.Token}
                finally{$stream.Dispose();$cts.Dispose()}
            } else {
                Save-VerifiedDownload $asset.url $final $asset.size $asset.sha256
            }
        }
    } finally {
        if($bundle){$bundle.Dispose()}
        if($archive -and (Test-Path -LiteralPath $archive)){Remove-Item -LiteralPath $archive}
    }
 } finally {$http.Dispose()}
} else {
    # Retest the exact binary and model bytes already frozen into the application.
    $trusted=(Get-Content -LiteralPath (Join-Path $PSScriptRoot 'verified-worker-sha256.txt') -Raw).Trim()
    if($Preset -ne 'small' -or $trusted -notmatch '^[a-f0-9]{64}$' -or
       (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant() -ne $trusted){throw 'Pinned worker digest mismatch'}
    foreach($asset in $model.files){
        $f=Join-Path $dest $asset.name
        if((Get-Item -LiteralPath $f).Length -ne $asset.size -or
          (Get-FileHash -LiteralPath $f -Algorithm SHA256).Hash.ToLowerInvariant() -ne $asset.sha256){throw 'Pinned model digest mismatch'}
    }
}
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

function Run-Worker([byte[]]$Payload,[switch]$WithGeometry){
    $si=[Diagnostics.ProcessStartInfo]::new()
    $si.FileName=$exe
    $si.ArgumentList.Add($Preset)
    if($WithGeometry){$si.ArgumentList.Add("--token-geometry")}
    $si.UseShellExecute=$false
    $si.CreateNoWindow=$true
    $si.RedirectStandardInput=$true
    $si.RedirectStandardOutput=$true
    $si.StandardOutputEncoding=[Text.Encoding]::UTF8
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
function Test-TokenGeometry([byte[]]$Payload,$Baseline,[int]$Width,[int]$Height,[string]$Name){
    $probe=Run-Worker $Payload -WithGeometry
    if($probe.exitCode -ne 0){throw 'Optional token geometry inference failed'}
    $doc=$probe.stdout|ConvertFrom-Json
    if($doc.version -ne 1 -or $doc.width -ne $Width -or $doc.height -ne $Height -or $doc.token_geometry -ne 'ctc-estimate'){throw 'Token geometry schema invalid'}
    if($doc.text -cne $Baseline.text){throw 'Capturing token geometry altered recognized text'}
    $covered=0;$total=0
    foreach($word in $doc.words){
        if(!$word.tokens){continue}
        $covered++
        if(($word.tokens.text -join '') -cne $word.text){throw 'Token text does not map to line'}
        foreach($token in $word.tokens){
            $total++
            if($token.points.Count -ne 4 -or $token.score -lt 0 -or $token.score -gt 1){throw 'Invalid token shape/score'}
            foreach($point in $token.points){
                if($point.Count -ne 2 -or ![double]::IsFinite($point[0]) -or ![double]::IsFinite($point[1]) -or $point[0] -lt 0 -or $point[0] -gt $Width -or $point[1] -lt 0 -or $point[1] -gt $Height){throw 'Token geometry out of bounds'}
            }
        }
    }
    if($covered -lt 1 -or $total -lt 1 -or $total -gt 4096){throw 'No usable bounded token geometry'}
    [ordered]@{fixture=$Name;scope='CTC token quadrilaterals are estimated, not exact glyph shapes';lines=$doc.words.Count;alignedLines=$covered;tokens=$total;elapsedMs=$probe.elapsedMs;sampledPeakWorkingSetBytes=$probe.sampledPeakWorkingSetBytes;result=$doc}
}
if($TokenGeometry){
    if($ExistingVerifiedPack){throw 'Do not request unverified geometry from the app-pinned worker'}
    $tokenReports=@(Test-TokenGeometry $png $result 600 200 'english')
}
if($Documents -and !$ExistingVerifiedPack){throw 'Documents benchmark requires exact app-pinned pack'}
if($Bilingual -or $Documents){. (Join-Path $PSScriptRoot 'test-bilingual-guest.ps1')}
if($Documents){. (Join-Path $PSScriptRoot 'test-documents-guest.ps1')}

if($TokenGeometry){$tokenReports|ConvertTo-Json -Depth 15|Set-Content -LiteralPath (Join-Path $PSScriptRoot "guest-token-geometry-report.json") -Encoding utf8}
