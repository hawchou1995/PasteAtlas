# Keep only measured numbers and protocol flags. Never export raw guest output.
function Read-InteractionNumber($Value) {
    if ($Value -isnot [int] -and $Value -isnot [long] -and $Value -isnot [double]) {
        throw 'Invalid interaction numeric field'
    }
    if (![double]::IsFinite($Value) -or $Value -lt 0) { throw 'Invalid interaction timing' }
    return $Value
}
function Read-Interaction([string[]]$Lines) {
    $existing=@($Lines -cmatch '^M2_EXISTING ')
    $interaction=@($Lines -cmatch '^M2_INTERACTION ')
    if ($existing.Count -ne 15 -or $interaction.Count -ne 1 -or
        @($Lines -ceq 'M2_EDITOR_READY').Count -ne 1 -or @($Lines -ceq 'M2_INTERACTION_PASS').Count -ne 1) {
        throw 'Interaction marker count mismatch'
    }
    $starts=for($i=0;$i -lt 15;$i++) {
        $row=($existing[$i] -replace '^M2_EXISTING ','') | ConvertFrom-Json
        $round=Read-InteractionNumber $row.round
        $ready=Read-InteractionNumber $row.readyMs
        $frame=Read-InteractionNumber $row.firstFrameMs
        if ($round -ne ($i%3) -or $ready -gt $frame) { throw 'Existing profile sample mismatch' }
        [ordered]@{processIndex=[int][Math]::Floor($i/3)+1;round=$round;readyMs=$ready;firstFrameMs=$frame}
    }
    $obj=($interaction[0] -replace '^M2_INTERACTION ','') | ConvertFrom-Json
    $report=[ordered]@{existing=$starts}
    foreach($key in @('wakeMs','pasteMs')) {
        if ($obj.$key -isnot [array] -or $obj.$key.Count -ne 30) { throw 'Incomplete interaction sample' }
        $report[$key]=@(foreach($ms in $obj.$key) { Read-InteractionNumber $ms })
    }
    foreach($key in @('compositionBlocked','staleBlocked','focusBlocked','noRecapture','hotkeyReleased','html','rtf','dib','hdrop')) {
        if ($obj.$key -isnot [bool] -or !$obj.$key) { throw 'Interaction contract flag missing' }
        $report[$key]=$true
    }
    if ($obj.imeContext -isnot [bool] -or (Read-InteractionNumber $obj.unicode) -ne 15 -or
        (Read-InteractionNumber $obj.fallbacks) -ne 2) { throw 'Interaction contract count mismatch' }
    $report.imeContext=$obj.imeContext
    $report.unicode=$obj.unicode
    $report.fallbacks=$obj.fallbacks
    return $report
}
