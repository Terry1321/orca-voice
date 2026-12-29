<#
.SYNOPSIS
    Build OrcaVoice (Rust audio/state-machine core + C# WPF UI + minimalist vector icon).
.EXAMPLE
    .\build.ps1
    powershell -ExecutionPolicy Bypass -File .\build.ps1
#>
param(
    [string]$OutputDir = "",
    [switch]$SkipRust,
    [switch]$SkipUi,
    [switch]$DebugBuild
)

$ErrorActionPreference = "Stop"
$repoRoot = $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutputDir)) {
    $OutputDir = Join-Path $repoRoot "build"
}
New-Item -ItemType Directory -Force -Path $OutputDir | Out-Null

# 1) Build Rust Core (orcavoice-core.exe)
if (-not $SkipRust) {
    $cargo = Get-Command cargo -ErrorAction SilentlyContinue
    if (-not $cargo) {
        $candidates = @()
        if (-not [string]::IsNullOrWhiteSpace($env:CARGO_HOME)) {
            $candidates += (Join-Path $env:CARGO_HOME "bin\cargo.exe")
        }
        $candidates += (Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe")
        $cargoExe = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
        if (-not $cargoExe) {
            throw "cargo not found. Install Rust toolchain from https://rustup.rs/ (or ensure CARGO_HOME\bin is in PATH)."
        }
    } else {
        $cargoExe = $cargo.Source
    }

    $rustDir = Join-Path $repoRoot "src-rust"
    $profile = if ($DebugBuild) { "debug" } else { "release" }
    Write-Host "[1/3] Building Rust core ($profile)..." -ForegroundColor Cyan

    Push-Location $rustDir
    try {
        if ($DebugBuild) {
            & $cargoExe build
        } else {
            & $cargoExe build --release
        }
        if ($LASTEXITCODE -ne 0) {
            throw "Rust core build failed with exit code $LASTEXITCODE"
        }
    } finally {
        Pop-Location
    }

    $targetBase = if (-not [string]::IsNullOrWhiteSpace($env:CARGO_TARGET_DIR)) {
        $env:CARGO_TARGET_DIR
    } else {
        Join-Path $rustDir "target"
    }
    $coreSrc = Join-Path $targetBase "$profile\orcavoice-core.exe"
    $coreDst = Join-Path $OutputDir "orcavoice-core.exe"
    Copy-Item -Force $coreSrc $coreDst
    $coreKb = [math]::Round((Get-Item $coreDst).Length / 1KB, 1)
    Write-Host "  -> Core OK: $coreDst ($coreKb KB)" -ForegroundColor Green
}

# 2) Generate minimalist multi-size .ico + build WPF UI (OrcaVoice.exe)
if (-not $SkipUi) {
    $framework = "$env:windir\Microsoft.NET\Framework64\v4.0.30319"
    $csc = Join-Path $framework "csc.exe"
    $wpf = Join-Path $framework "WPF"
    if (-not (Test-Path $csc)) {
        throw "csc.exe not found at $csc (.NET Framework 4.x x64 required)."
    }

    $icoPath = Join-Path $OutputDir "app-icon-xiaoka.ico"
    $iconSrc = Join-Path $repoRoot "scripts\generate-icon.cs"
    $iconArgs = @()
    if (Test-Path $iconSrc) {
        Write-Host "[2/3] Generating minimalist app icon..." -ForegroundColor Cyan
        $iconGenExe = Join-Path $OutputDir "_gen_icon_tmp.exe"
        & $csc /nologo /utf8output /codepage:65001 /target:exe /platform:x64 /optimize+ /warn:4 /warnaserror+ `
            /out:$iconGenExe /r:System.dll /r:System.Drawing.dll $iconSrc
        if ($LASTEXITCODE -ne 0) {
            throw "Icon generator compilation failed with exit code $LASTEXITCODE"
        }
        & $iconGenExe $icoPath
        if ($LASTEXITCODE -ne 0) {
            throw "Icon generation failed with exit code $LASTEXITCODE"
        }
        Remove-Item -Force -ErrorAction SilentlyContinue $iconGenExe
        if (Test-Path $icoPath) {
            $iconArgs = @("/win32icon:$icoPath")
        }
    }

    Write-Host "[3/3] Building WPF UI (zero warnings)..." -ForegroundColor Cyan
    $uiDir = Join-Path $repoRoot "src-ui"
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
        "SettingsVoicePanel.cs",
        "IpcVoice.cs",
        "VoiceSelfTest.cs",
        "SettingsWindow.cs",
        "Program.cs"
    ) | ForEach-Object { Join-Path $uiDir $_ }

    $uiDst = Join-Path $OutputDir "OrcaVoice.exe"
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

    & $csc `
        /nologo /utf8output /codepage:65001 /target:winexe /platform:x64 /optimize+ /warn:4 /warnaserror+ `
        @iconArgs `
        /out:$uiDst `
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
        throw "WPF UI build failed with exit code $LASTEXITCODE"
    }
    $uiKb = [math]::Round((Get-Item $uiDst).Length / 1KB, 1)
    Write-Host "  -> UI OK: $uiDst ($uiKb KB)" -ForegroundColor Green
}

Write-Host "`nOrcaVoice v7.1.0 build complete: $OutputDir" -ForegroundColor Green
