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
    "IpcDesktop.cs",
    "BubbleCaptionBar.cs",
    "BubblePanels.cs",
    "BubbleNeedsYouView.cs",
    "BubbleReadingBar.cs",
    "BubbleWindowWeType.cs",
    "OrcaMainWindowBridge.cs",
    "AppWindowBridge.cs",
    "WeChatSearchLogic.cs",
    "WeChatVision.cs",
    "ClipboardBackup.cs",
    "WeChatDropdown.cs",
    "WeChatLiveSurface.cs",
    "WeChatContactBridge.cs",
    "NativeInput.cs",
    "WheelScroll.cs",
    "WeChatChatLayout.cs",
    "WeChatChatActions.cs",
    "BrowserTabBridge.cs",
    "BrowserTabCloser.cs",
    "UiTree.cs",
    "OfficeBridge.cs",
    "BubbleAutoNumbers.cs",
    "NumbersSelfTest.cs",
    "VisualNumberOverlay.cs",
    "WeChatListScanner.cs",
    "UiaElementScanner.cs",
    "BrowserNavBridge.cs",
    "WeChatComposeBridge.cs",
    "DesktopPlanRunner.cs",
    "DesktopSelfTest.cs",
    "ControlSelfTest.cs",
    "WeChatSelfTest.cs",
    "BubbleWindowAppSwitch.cs",
    "BubbleDesktop.cs",
    "BubbleWindow.cs",
    "SettingsCmdEnrollPanel.cs",
    "SettingsAsrPanel.cs",
    "VoiceSelfTest.cs",
    "SettingsVoicePanel.cs",
    "IpcVoice.cs",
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

# Text recognition built into Windows: runtime facades plus the Windows metadata (no NuGet, no download).
$winrtArgs = @("System.Runtime.dll", "System.Runtime.WindowsRuntime.dll") | ForEach-Object { "/r:$framework\$_" }
foreach ($facade in @("System.Runtime.dll", "System.Runtime.WindowsRuntime.dll")) {
    if (-not (Test-Path "$framework\$facade")) { throw "$facade not found at $framework (.NET Framework 4.8 x64 required)." }
}
$winmdNames = @("Foundation", "Globalization", "Graphics", "Media", "Storage") | ForEach-Object { "$env:windir\System32\WinMetadata\Windows.$_.winmd" }
if (-not ($winmdNames | Where-Object { -not (Test-Path $_) })) {
    $winrtArgs += $winmdNames | ForEach-Object { "/r:$_" }
} else {
    $sdkWinmd = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\UnionMetadata\*\Windows.winmd" -ErrorAction SilentlyContinue |
        Where-Object { $_.Directory.Name -match '^\d+(\.\d+)+$' } |
        Sort-Object { [version]$_.Directory.Name } -Descending | Select-Object -First 1
    if (-not $sdkWinmd) { throw "Windows metadata not found: need System32\WinMetadata or a Windows 10/11 SDK (UnionMetadata\Windows.winmd)." }
    $winrtArgs += "/r:$($sdkWinmd.FullName)"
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
    @winrtArgs `
    @sources

if ($LASTEXITCODE -ne 0) {
    throw "OrcaVoice v7.1.0 UI compilation failed with exit code $LASTEXITCODE"
}
Write-Host "UI v7.1.0 build succeeded (zero warnings): $outExe ($([math]::Round((Get-Item $outExe).Length/1KB,1)) KB)"
