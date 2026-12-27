<#
.SYNOPSIS
    Install OrcaVoice to %LOCALAPPDATA%\OrcaVoice (or a custom directory) without overwriting user config.
.EXAMPLE
    .\install.ps1 -CreateDesktopShortcut
    .\install.ps1 -InstallDir "D:\Apps\OrcaVoice" -CreateDesktopShortcut -EnableAutostart -SkipBuild
#>
param(
    [string]$InstallDir = "",
    [switch]$SkipBuild,
    [switch]$CreateDesktopShortcut,
    [switch]$EnableAutostart
)

$ErrorActionPreference = "Stop"
$repoRoot = $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = Join-Path $env:LOCALAPPDATA "OrcaVoice"
}

$buildDir = Join-Path $repoRoot "build"
if (-not $SkipBuild) {
    & (Join-Path $repoRoot "build.ps1") -OutputDir $buildDir
    if ($LASTEXITCODE -ne 0) {
        throw "Build failed."
    }
}

$coreExe = Join-Path $buildDir "orcavoice-core.exe"
$uiExe = Join-Path $buildDir "OrcaVoice.exe"
if (-not (Test-Path $coreExe) -or -not (Test-Path $uiExe)) {
    throw "Missing compiled binaries in $buildDir. Run .\build.ps1 first."
}

# Create standard directory tree (preserves existing models, enrollment & settings)
$dirs = @(
    $InstallDir,
    (Join-Path $InstallDir "libs"),
    (Join-Path $InstallDir "llama"),
    (Join-Path $InstallDir "logs"),
    (Join-Path $InstallDir "enrollment"),
    (Join-Path $InstallDir "enrollment\commands"),
    (Join-Path $InstallDir "models\kws-zipformer"),
    (Join-Path $InstallDir "models\asr-streaming-zh\sherpa-onnx-streaming-zipformer-zh-14M-2023-02-23"),
    (Join-Path $InstallDir "models\sensevoice-small"),
    (Join-Path $InstallDir "models\silero-vad"),
    (Join-Path $InstallDir "models\qwen3-0.6b")
)
foreach ($d in $dirs) {
    New-Item -ItemType Directory -Force -Path $d | Out-Null
}

Copy-Item -Force $coreExe (Join-Path $InstallDir "orcavoice-core.exe")
Copy-Item -Force $uiExe (Join-Path $InstallDir "OrcaVoice.exe")

$icoSrc = Join-Path $buildDir "app-icon-xiaoka.ico"
$icoDst = Join-Path $InstallDir "app-icon-xiaoka.ico"
if (Test-Path $icoSrc) {
    Copy-Item -Force $icoSrc $icoDst
}

# Copy example config & keyword templates without overwriting user customizations
Copy-Item -Force (Join-Path $repoRoot "config\settings.example.json") (Join-Path $InstallDir "settings.example.json")
foreach ($example in @("app_targets.example.json", "wechat_contacts.example.json")) {
    Copy-Item -Force (Join-Path $repoRoot "config\$example") (Join-Path $InstallDir $example)
}

$wakeSrc = Join-Path $repoRoot "config\keywords.txt"
if (-not (Test-Path $wakeSrc)) {
    $wakeSrc = Join-Path $repoRoot "config\keywords_wake.example.txt"
}
$wakeDst = Join-Path $InstallDir "models\kws-zipformer\keywords_wake.txt"
if (-not (Test-Path $wakeDst)) {
    Copy-Item $wakeSrc $wakeDst
    Write-Host "Installed default wake keywords -> $wakeDst"
}
$cmdDst = Join-Path $InstallDir "models\kws-zipformer\keywords_cmd.txt"
if (-not (Test-Path $cmdDst)) {
    Copy-Item (Join-Path $repoRoot "config\keywords_cmd.example.txt") $cmdDst
    Write-Host "Installed default command keywords -> $cmdDst"
}

function New-ShortcutFile {
    param([string]$ShortcutPath, [string]$TargetPath, [string]$WorkingDir, [string]$IconPath)
    $wsh = New-Object -ComObject WScript.Shell
    $sc = $wsh.CreateShortcut($ShortcutPath)
    $sc.TargetPath = $TargetPath
    $sc.WorkingDirectory = $WorkingDir
    if (Test-Path $IconPath) {
        $sc.IconLocation = "$IconPath,0"
    }
    $sc.Save()
}

$installedUi = Join-Path $InstallDir "OrcaVoice.exe"
if ($CreateDesktopShortcut) {
    $desktop = [Environment]::GetFolderPath("Desktop")
    $lnk = Join-Path $desktop "小冰小冰.lnk"
    New-ShortcutFile -ShortcutPath $lnk -TargetPath $installedUi -WorkingDir $InstallDir -IconPath $icoDst
    Write-Host "Created desktop shortcut -> $lnk" -ForegroundColor Green
}

if ($EnableAutostart) {
    $startup = [Environment]::GetFolderPath("Startup")
    $lnk = Join-Path $startup "OrcaVoice.lnk"
    New-ShortcutFile -ShortcutPath $lnk -TargetPath $installedUi -WorkingDir $InstallDir -IconPath $icoDst
    Write-Host "Created startup shortcut -> $lnk" -ForegroundColor Green
}

Write-Host "`nInstalled OrcaVoice v6.3.0 -> $InstallDir" -ForegroundColor Green
Write-Host "Next steps:" -ForegroundColor Yellow
Write-Host "  1. Place sherpa-onnx DLLs in $InstallDir\libs\ and open-source models in $InstallDir\models\ (see README.md)."
Write-Host "  2. Launch $installedUi (double-click tray icon to run 3-pass voice wake enrollment)."
Write-Host "  3. If installing outside %LOCALAPPDATA%\OrcaVoice, set user env var ORCAVOICE_HOME=$InstallDir."
