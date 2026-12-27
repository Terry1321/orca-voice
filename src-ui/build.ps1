$ErrorActionPreference = "Stop"
$srcDir = $PSScriptRoot
$outExe = if (-not [string]::IsNullOrWhiteSpace($env:ORCAVOICE_UI_OUT)) {
    $env:ORCAVOICE_UI_OUT
} else {
    Join-Path (Split-Path -Parent $PSScriptRoot) "OrcaVoice.exe"
}
$outDir = Split-Path -Parent $outExe
if (-not [string]::IsNullOrWhiteSpace($outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}

$framework = "$env:windir\Microsoft.NET\Framework64\v4.0.30319"
$wpf = "$framework\WPF"
if (-not (Test-Path "$framework\csc.exe")) {
    throw "csc.exe not found at $framework\csc.exe (.NET Framework 4.x x64 required)."
}

$sources = @(
    "UiLogger.cs",
    "WeTypeController.cs",
    "GlassTheme.cs",
    "MarkdownRenderer.cs",
    "IpcClient.cs",
    "BubbleCaptionBar.cs",
    "BubblePanels.cs",
    "BubbleNeedsYouView.cs",
    "BubbleReadingBar.cs",
    "BubbleWindowWeType.cs",
    "OrcaMainWindowBridge.cs",
    "AppWindowBridge.cs",
    "WeChatContactBridge.cs",
    "BubbleWindowAppSwitch.cs",
    "BubbleWindow.cs",
    "SettingsCmdEnrollPanel.cs",
    "SettingsWindow.cs",
    "Program.cs"
) | ForEach-Object { Join-Path $srcDir $_ }

$homeDir = if (-not [string]::IsNullOrWhiteSpace($env:ORCAVOICE_HOME)) {
    $env:ORCAVOICE_HOME
} else {
    Join-Path $env:LOCALAPPDATA "OrcaVoice"
}
$icoCandidates = @(
    (Join-Path $outDir "app-icon-xiaoka.ico"),
    (Join-Path $homeDir "app-icon-xiaoka.ico")
)
$icoPath = $icoCandidates | Where-Object { Test-Path $_ } | Select-Object -First 1
$iconArgs = @()
if (-not [string]::IsNullOrWhiteSpace($icoPath)) {
    $iconArgs = @("/win32icon:$icoPath")
}

& "$framework\csc.exe" `
    /nologo /utf8output /codepage:65001 /target:winexe /platform:x64 /optimize+ /warn:4 /warnaserror+ `
    @iconArgs `
    /out:$outExe `
    /r:System.dll `
    /r:System.Core.dll `
    /r:System.Drawing.dll `
    /r:System.Windows.Forms.dll `
    /r:System.Web.Extensions.dll `
    /r:System.Xaml.dll `
    /r:"$wpf\WindowsBase.dll" `
    /r:"$wpf\PresentationCore.dll" `
    /r:"$wpf\PresentationFramework.dll" `
    /r:"$wpf\UIAutomationClient.dll" `
    /r:"$wpf\UIAutomationTypes.dll" `
    @sources

if ($LASTEXITCODE -ne 0) {
    throw "OrcaVoice v6.3.0 UI compilation failed with exit code $LASTEXITCODE"
}
Write-Host "UI v6.3.0 build succeeded (zero warnings): $outExe ($([math]::Round((Get-Item $outExe).Length/1KB,1)) KB)"
