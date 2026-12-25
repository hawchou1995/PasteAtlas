# Fixed synthetic forms only; no real invoice, tax identifier, customer or clipboard data.
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Document benchmark is disposable Windows guest only.'
}
function Cell([string]$id,[string]$text,[int]$x,[int]$y,[int]$w,[int]$h,[int]$size=24,[bool]$border=$true,[bool]$critical=$false){
    @{id=$id;text=$text;x=$x;y=$y;w=$w;h=$h;size=$size;border=$border;critical=$critical}
}
$table=@(Cell 'title' '库存明细表（合成样张）' 20 4 860 55 30 $false)
$rows=@(
    @('项目','数量','金额'),
    @('包装箱','12','36.00'),
    @('缓冲垫','8','24.00'),
    @('合计','20','60.00')
)
for($row=0;$row -lt $rows.Count;$row++){
    for($col=0;$col -lt 3;$col++){
        $x=@(20,380,650)[$col];$width=@(360,270,230)[$col]
        $table+=Cell "r$row-c$col" $rows[$row][$col] $x (60+$row*62) $width 62 25 $true ($row -gt 0 -and $col -gt 0)
    }
}
$receipt=@(Cell 'title' '收货单（合成样张）' 20 5 860 55 30 $false)
$fields=@(
    @('单据编号','TEST-R001'),
    @('收货日期','2026-12-25'),
    @('供应商','模拟单位 A'),
    @('收货数量','12 件'),
    @('货物金额','36.00 元'),
    @('备注','仅供 OCR 测试')
)
for($row=0;$row -lt $fields.Count;$row++){
    $receipt+=Cell "label-$row" $fields[$row][0] 20 (60+$row*53) 250 53 23 $true
    $receipt+=Cell "value-$row" $fields[$row][1] 270 (60+$row*53) 610 53 23 $true ($row -in 0,1,3,4)
}
$invoice=@(
    Cell 'title' '模拟发票（OCR 测试）' 20 4 900 54 29 $false
    Cell 'warning' '模拟样张，不可报销' 20 58 900 44 23 $false
    Cell 'serial-label' '票据编号' 20 105 210 54 23 $true
    Cell 'serial' 'TEST-INV-001' 230 105 270 54 23 $true $true
    Cell 'date-label' '开票日期' 500 105 190 54 23 $true
    Cell 'date' '2026-12-25' 690 105 230 54 23 $true $true
    Cell 'buyer-label' '购方' 20 159 210 54 23 $true
    Cell 'buyer' '模拟单位 A' 230 159 690 54 23 $true
)
$invoiceRows=@(@('项目','金额（元）','税额（元）'),@('包装箱','36.00','4.68'),@('缓冲垫','24.00','3.12'))
for($row=0;$row -lt $invoiceRows.Count;$row++){
    for($col=0;$col -lt 3;$col++){
        $x=@(20,440,680)[$col];$width=@(420,240,240)[$col]
        $invoice+=Cell "r$row-c$col" $invoiceRows[$row][$col] $x (213+$row*57) $width 57 24 $true ($row -gt 0 -and $col -gt 0)
    }
}
$invoice+=Cell 'total-label' '价税合计（元）' 20 384 420 61 25 $true
$invoice+=Cell 'total' '67.80' 440 384 480 61 25 $true $true
$fixtures=@(
    @{name='table';width=900;height=335;cells=$table},
    @{name='receipt';width=900;height=405;cells=$receipt},
    @{name='invoice';width=940;height=465;cells=$invoice}
)
# Box overlap is an evaluation against known fixture regions, not a claimed table parser.
function Get-CellAllocation([object[]]$cells,[object[]]$words){
    $assigned=@{}; $unmapped=@(); $indices=@()
    foreach($c in $cells){$assigned[$c.id]=@()}
    foreach($word in $words){
        $area=[double]$word.width*$word.height
        if($area -le 0){throw 'Invalid OCR geometry'}
        $best=-1;$fraction=0.0
        for($i=0;$i -lt $cells.Count;$i++){
            $c=$cells[$i]
            $overlapW=[Math]::Max(0,[Math]::Min($word.x+$word.width,$c.x+$c.w)-[Math]::Max($word.x,$c.x))
            $overlapH=[Math]::Max(0,[Math]::Min($word.y+$word.height,$c.y+$c.h)-[Math]::Max($word.y,$c.y))
            $f=$overlapW*$overlapH/$area
            if($f -gt $fraction){$fraction=$f;$best=$i}
        }
        if($best -lt 0 -or $fraction -lt 0.75){$unmapped+=@($word);continue}
        $indices+=@($best)
        $assigned[$cells[$best].id]+= @($word)
    }
    $cellResults=@()
    foreach($c in $cells){
        $boxes=@($assigned[$c.id]|Sort-Object -Property y,x)
        $txt=($boxes|ForEach-Object{$_.text}) -join ' '
        $expectedNorm=Normalize-Text $c.text
        $actualNorm=Normalize-Text $txt
        $cellResults+=@([ordered]@{id=$c.id;reference=$c.text;recognized=$txt;exact=($actualNorm -ceq $expectedNorm);detected=($boxes.Count -gt 0);critical=$c.critical;
            normalizedCer=(Get-EditDistance $expectedNorm $actualNorm)/[Math]::Max(1,$expectedNorm.Length)})
    }
    $order=$unmapped.Count -eq 0
    for($i=1;$i -lt $indices.Count;$i++){if($indices[$i] -lt $indices[$i-1]){$order=$false}}
    $critical=@($cellResults|Where-Object {$_.critical})
    [ordered]@{cells=$cellResults;exactCells=@($cellResults|Where-Object {$_.exact}).Count;detectedCells=@($cellResults|Where-Object {$_.detected}).Count;
        totalCells=$cellResults.Count;criticalExact=@($critical|Where-Object {$_.exact}).Count;criticalTotal=$critical.Count;unmapped=$unmapped;rowMajorOrder=$order}
}
$unit=Get-CellAllocation @(@{id='a';text='A';x=0;y=0;w=100;h=100;critical=$true},@{id='b';text='B';x=100;y=0;w=100;h=100;critical=$false}) @(
    @{text='A';x=10;y=10;width=30;height=30},@{text='B';x=120;y=10;width=30;height=30})
if($unit.exactCells -ne 2 -or !$unit.rowMajorOrder){throw 'Geometry metrics self-test failed'}
$documentReports=@()
foreach($fixture in $fixtures){
    $bmp=[Drawing.Bitmap]::new($fixture.width,$fixture.height)
    $graphics=[Drawing.Graphics]::FromImage($bmp)
    $pen=[Drawing.Pen]::new([Drawing.Color]::FromArgb(125,125,125),1.0)
    try{
        $graphics.Clear([Drawing.Color]::White)
        $graphics.TextRenderingHint=[Drawing.Text.TextRenderingHint]::AntiAliasGridFit
        foreach($c in $fixture.cells){
            if($c.border){$graphics.DrawRectangle($pen,$c.x,$c.y,$c.w,$c.h)}
            $font=[Drawing.Font]::new('Microsoft YaHei UI',[single]$c.size,[Drawing.FontStyle]::Regular,[Drawing.GraphicsUnit]::Pixel)
            try{
                if($font.FontFamily.Name -notmatch 'Microsoft YaHei'){throw 'Fixture font unavailable'}
                $measured=$graphics.MeasureString($c.text,$font)
                if($measured.Width -gt ($c.w-14) -or $measured.Height -gt ($c.h-8)){throw "Fixture text may clip: $($c.id)"}
                $graphics.DrawString($c.text,$font,[Drawing.Brushes]::Black,[single]($c.x+8),[single]($c.y+($c.h-$measured.Height)/2))
            }finally{$font.Dispose()}
        }
        $pngPath=Join-Path $PSScriptRoot "guest-document-$($fixture.name).png"
        $bmp.Save($pngPath,[Drawing.Imaging.ImageFormat]::Png)
    }finally{$pen.Dispose();$graphics.Dispose();$bmp.Dispose()}
    $worker=Run-Worker ([IO.File]::ReadAllBytes($pngPath))
    if($worker.exitCode -ne 0){throw "Document inference failed: $($fixture.name)"}
    $result=$worker.stdout|ConvertFrom-Json
    if($result.version -ne 1 -or $result.width -ne $fixture.width -or $result.height -ne $fixture.height){throw 'Document response dimensions invalid'}
    $allocation=Get-CellAllocation $fixture.cells $result.words
    $reference=@($fixture.cells|ForEach-Object{$_.text})
    $report=[ordered]@{fixture=$fixture.name;textMetrics=(Get-Metrics $reference $result.text);layout=$allocation;
        referenceRegions=$fixture.cells;geometry=$result.words;elapsedMs=$worker.elapsedMs;
        sampledPeakPrivateBytes=$worker.sampledPeakPrivateBytes;sampledPeakWorkingSetBytes=$worker.sampledPeakWorkingSetBytes;
        scope='synthetic screenshot; region allocation is a ground-truth evaluator, not automatic table structure extraction'}
    $documentReports+=@($report)
}
$documentReports|ConvertTo-Json -Depth 16|Set-Content -LiteralPath (Join-Path $PSScriptRoot 'guest-document-report.json') -Encoding utf8
$documentReports|ConvertTo-Json -Depth 16
