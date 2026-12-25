# Called only by test-model-guest.ps1 after successful, hash-verified real inference.
# No clipboard or user file is read. All reference pixels and text are generated here.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Bilingual benchmark is disposable Windows guest only.'
}
function Normalize-Text([string]$s) { ($s.Normalize() -replace '\s','') }
function Get-EditDistance([string]$a,[string]$b) {
    $previous=[int[]]::new($b.Length+1)
    for($j=0;$j -le $b.Length;$j++){$previous[$j]=$j}
    for($i=1;$i -le $a.Length;$i++){
        $current=[int[]]::new($b.Length+1);$current[0]=$i
        for($j=1;$j -le $b.Length;$j++){
            $cost=if($a[$i-1] -ceq $b[$j-1]){0}else{1}
            $current[$j]=[Math]::Min([Math]::Min($current[$j-1]+1,$previous[$j]+1),$previous[$j-1]+$cost)
        }
        $previous=$current
    }
    $previous[$b.Length]
}
if((Get-EditDistance '剪贴板' '剪贴') -ne 1 -or (Get-EditDistance 'OCR' 'OCR') -ne 0 -or (Get-EditDistance '' '图') -ne 1){throw 'CER metric self-test failed'}
function Get-Metrics([string[]]$expected,[string]$actual){
    $reference=$expected -join "`n"
    $normalized=Normalize-Text $reference
    $actualNorm=Normalize-Text $actual
    $missed=@($expected | Where-Object { !$actualNorm.Contains((Normalize-Text $_),[StringComparison]::Ordinal) })
    $positions=@($expected|ForEach-Object{$actualNorm.IndexOf((Normalize-Text $_),[StringComparison]::Ordinal)})
    $ordered=$true
    for($i=0;$i -lt $positions.Count;$i++){if($positions[$i] -lt 0 -or ($i -gt 0 -and $positions[$i] -lt $positions[$i-1])){$ordered=$false}}
    [ordered]@{strictCer=(Get-EditDistance $reference $actual)/[Math]::Max(1,$reference.Length);
        normalizedCer=(Get-EditDistance $normalized $actualNorm)/[Math]::Max(1,$normalized.Length);
        exactLinesMissing=$missed;referenceOrder=$ordered;actual=$actual}
}
function New-SyntheticFixture([string]$Name,[object[]]$Lines,[int]$Width,[int]$Height){
    $bmp=[Drawing.Bitmap]::new($Width,$Height);$graphics=[Drawing.Graphics]::FromImage($bmp)
    try{
        $graphics.Clear([Drawing.Color]::White)
        $graphics.TextRenderingHint=[Drawing.Text.TextRenderingHint]::AntiAliasGridFit
        foreach($row in $Lines){
            $font=[Drawing.Font]::new('Microsoft YaHei UI',[single]$row.size,[Drawing.FontStyle]::Regular,[Drawing.GraphicsUnit]::Pixel)
            $brush=[Drawing.SolidBrush]::new([Drawing.Color]::FromArgb($row.gray,$row.gray,$row.gray))
            try{
                if($font.FontFamily.Name -notmatch 'Microsoft YaHei'){throw 'Known Chinese fixture font unavailable'}
                $graphics.DrawString($row.text,$font,$brush,[single]$row.x,[single]$row.y)
            }finally{$font.Dispose();$brush.Dispose()}
        }
        $file=Join-Path $PSScriptRoot "guest-bilingual-$Name.png"
        $bmp.Save($file,[Drawing.Imaging.ImageFormat]::Png)
        $file
    }finally{$graphics.Dispose();$bmp.Dispose()}
}
$fixtures=@(
    @{name='normal';width=900;height=180;lines=@(
        @{text='剪贴板历史｜已固定 2 项';size=32;gray=10;x=24;y=20},
        @{text='设置 / OCR：本地优先，版本 0.5.2';size=24;gray=10;x=24;y=95})},
    @{name='compact';width=900;height=220;lines=@(
        @{text='类别：文本';size=22;gray=70;x=24;y=28},
        @{text='状态：已同步';size=22;gray=70;x=465;y=28},
        @{text='扫描结果 42';size=18;gray=125;x=24;y=105},
        @{text='本地识别 OCR';size=18;gray=125;x=465;y=105})}
)
$reports=@()
foreach($fixture in $fixtures){
    $pngPath=New-SyntheticFixture $fixture.name $fixture.lines $fixture.width $fixture.height
    $reference=@($fixture.lines|ForEach-Object{$_.text})
    $paddle=Run-Worker ([IO.File]::ReadAllBytes($pngPath))
    if($paddle.exitCode -ne 0){throw 'Bilingual worker failed'}
    $result=$paddle.stdout|ConvertFrom-Json
    if($result.version -ne 1 -or $result.width -ne $fixture.width -or $result.height -ne $fixture.height){throw 'Bilingual worker invalid geometry'}
    if($TokenGeometry){$tokenReports+=Test-TokenGeometry ([IO.File]::ReadAllBytes($pngPath)) $result $fixture.width $fixture.height $fixture.name}
    # Windows OCR baseline uses the same pixels; no package install on either host or CI.
    # If the hosted runner lacks Simplified Chinese OCR, record unavailable, not an accuracy win.
    $baseline=& powershell.exe -NoLogo -NoProfile -NonInteractive -File (Join-Path $PSScriptRoot 'test-winrt-guest.ps1') -Fixture $fixture.name
    if($LASTEXITCODE -ne 0){throw 'Windows OCR comparison helper failed'}
    $win=$baseline|ConvertFrom-Json
    $metrics=Get-Metrics $reference $result.text
    $winMetrics=if($win.status -eq 'ok'){Get-Metrics $reference $win.text}else{$null}
    $reports+= [ordered]@{fixture=$fixture.name;reference=$reference;geometry=$result.words;
        paddle=[ordered]@{metrics=$metrics;elapsedMs=$paddle.elapsedMs;sampledPeakPrivateBytes=$paddle.sampledPeakPrivateBytes;sampledPeakWorkingSetBytes=$paddle.sampledPeakWorkingSetBytes};
        windows=[ordered]@{status=$win.status;language=$win.language;elapsedMs=$win.elapsedMs;metrics=$winMetrics;scope='in-process WinRT timing plus PowerShell host memory';peakWorkingSetBytes=$win.peakWorkingSetBytes}}
}
$reports | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath (Join-Path $PSScriptRoot 'guest-bilingual-report.json') -Encoding utf8
$reports | ConvertTo-Json -Depth 12
