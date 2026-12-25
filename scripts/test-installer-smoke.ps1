param(
    [Parameter(Mandatory = $true)][string]$ArtifactDirectory,
    [string]$PaddlePackPath
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:RUNNER_OS -ne 'Windows') {
    throw 'Installer smoke test is restricted to a disposable GitHub-hosted Windows runner.'
}

function Get-PasteAtlasInstall {
    @(
        'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
        'HKLM:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*'
        'HKLM:\Software\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\*'
    ) | ForEach-Object {
        Get-ItemProperty -Path $_ -ErrorAction SilentlyContinue
    } | Where-Object { $_.DisplayName -eq 'PasteAtlas' }
}

function Invoke-SilentInstaller([string]$Exe) {
    $process = Start-Process -FilePath $Exe -ArgumentList '/S' -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Installer process exited with $($process.ExitCode)" }
}

$installers = @(Get-ChildItem -LiteralPath $ArtifactDirectory -File -Filter '*-setup.exe')
if ($installers.Count -ne 1) { throw 'Expected exactly one installer artifact.' }
if (@(Get-PasteAtlasInstall).Count -ne 0) { throw 'Runner is not clean.' }
$version = (Get-Content -Raw -LiteralPath 'package.json' | ConvertFrom-Json).version
Invoke-SilentInstaller $installers[0].FullName

$entries = @(Get-PasteAtlasInstall)
if ($entries.Count -ne 1 -or $entries[0].DisplayVersion -ne $version) {
    throw "Expected one installed PasteAtlas $version entry."
}
$installDir = ([string]$entries[0].InstallLocation).Trim()
# Tauri/NSIS stores InstallLocation with a surrounding pair of quotes.
if ($installDir.StartsWith('"') -and $installDir.EndsWith('"') -and $installDir.Length -gt 2) {
    $installDir = $installDir.Substring(1, $installDir.Length - 2)
}
if ([string]::IsNullOrWhiteSpace($installDir) -or $installDir.Contains('"') -or
    $installDir -notmatch '^[A-Za-z]:\\') {
    throw 'Installer did not register a valid absolute install directory.'
}
$installDir = (Resolve-Path -LiteralPath $installDir).Path
foreach ($relative in @('PasteAtlas.exe', 'uninstall.exe', 'mcp\pasteatlas-collaboration.mjs', 'mcp\packs.mjs')) {
    if (!(Test-Path -LiteralPath (Join-Path $installDir $relative) -PathType Leaf)) {
        throw "Missing installed artifact: $relative"
    }
}
foreach ($module in @('mcp\pasteatlas-collaboration.mjs','mcp\packs.mjs')) {
    node --check (Join-Path $installDir $module)
    if ($LASTEXITCODE -ne 0) { throw "Installed MCP module failed syntax validation: $module" }
}
& "$PSScriptRoot/test-preference-window.ps1" -Exe (Join-Path $installDir 'PasteAtlas.exe') -PaddlePackPath $PaddlePackPath
Invoke-SilentInstaller (Join-Path $installDir 'uninstall.exe')
if (@(Get-PasteAtlasInstall).Count -ne 0 -or (Test-Path -LiteralPath (Join-Path $installDir 'PasteAtlas.exe'))) {
    throw 'Uninstall left an application entry or binary.'
}
Write-Host 'Clean install, bundled MCP modules and uninstall passed on a disposable runner.'
