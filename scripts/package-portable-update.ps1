<#
.SYNOPSIS
    Package a lightweight OrcaVoice portable hot-update bundle (~2.5 MB, zero model weights)
    containing compiled binaries, the wake keywords template, apply-portable-update.ps1, SHA256SUMS.txt, and
    fetch-models.ps1 with models.lock.json for the optional sound models of v7.1.
.DESCRIPTION
    Intended for dual-machine workflows where one build host compiles Rust + WPF binaries and a
    primary workstation applies the verified portable zip in seconds without re-downloading models
    or overwriting personal settings / voice enrollment templates / keywords_custom.txt.
.EXAMPLE
    .\scripts\package-portable-update.ps1 -BuildFirst
    .\scripts\package-portable-update.ps1 -BuildDir .\build -OutputZip .\build\OrcaVoice-v7.1.0-portable-update.zip
#>
param(
    [string]$BuildDir = "",
    [string]$OutputZip = "",
    [string]$KeywordsWakePath = "",
    [switch]$BuildFirst
)

$ErrorActionPreference = "Stop"
$repoRoot = Split-Path -Parent $PSScriptRoot

if ([string]::IsNullOrWhiteSpace($BuildDir)) {
    $BuildDir = Join-Path $repoRoot "build"
}

if ($BuildFirst) {
    & (Join-Path $repoRoot "build.ps1") -OutputDir $BuildDir
    if ($LASTEXITCODE -ne 0) {
        throw "Build failed with exit code $LASTEXITCODE"
    }
}

$coreExe = Join-Path $BuildDir "orcavoice-core.exe"
$uiExe = Join-Path $BuildDir "OrcaVoice.exe"
$applyScript = Join-Path $PSScriptRoot "apply-portable-update.ps1"
$fetchScript = Join-Path $PSScriptRoot "fetch-models.ps1"
$modelsLock = Join-Path $repoRoot "config\models.lock.json"

foreach ($req in @($coreExe, $uiExe, $applyScript, $fetchScript, $modelsLock)) {
    if (-not (Test-Path -LiteralPath $req)) {
        throw "Required file missing: $req (run .\build.ps1 first or pass -BuildFirst)"
    }
}

if ([string]::IsNullOrWhiteSpace($KeywordsWakePath)) {
    $KeywordsWakePath = Join-Path $repoRoot "config\keywords.txt"
    if (-not (Test-Path -LiteralPath $KeywordsWakePath)) {
        $KeywordsWakePath = Join-Path $repoRoot "config\keywords_wake.example.txt"
    }
}
if (-not (Test-Path -LiteralPath $KeywordsWakePath)) {
    throw "keywords.txt wake source not found: $KeywordsWakePath"
}

if ([string]::IsNullOrWhiteSpace($OutputZip)) {
    $version = "dev"
    $cargoToml = Join-Path $repoRoot "src-rust\Cargo.toml"
    if (Test-Path -LiteralPath $cargoToml) {
        $m = Select-String -Path $cargoToml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1
        if ($m) { $version = $m.Matches[0].Groups[1].Value }
    }
    $OutputZip = Join-Path $BuildDir ("OrcaVoice-v{0}-portable-update.zip" -f $version)
}

$outParent = Split-Path -Parent $OutputZip
if (-not [string]::IsNullOrWhiteSpace($outParent)) {
    New-Item -ItemType Directory -Force -Path $outParent | Out-Null
}

$stageDir = Join-Path ([System.IO.Path]::GetTempPath()) ("orcavoice_pkg_" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Force -Path $stageDir | Out-Null

try {
    Copy-Item -LiteralPath $coreExe -Destination (Join-Path $stageDir "orcavoice-core.exe") -Force
    Copy-Item -LiteralPath $uiExe -Destination (Join-Path $stageDir "OrcaVoice.exe") -Force
    Copy-Item -LiteralPath $KeywordsWakePath -Destination (Join-Path $stageDir "keywords.txt") -Force
    Copy-Item -LiteralPath $applyScript -Destination (Join-Path $stageDir "apply-portable-update.ps1") -Force
    Copy-Item -LiteralPath $fetchScript -Destination (Join-Path $stageDir "fetch-models.ps1") -Force
    Copy-Item -LiteralPath $modelsLock -Destination (Join-Path $stageDir "models.lock.json") -Force

    # Generate SHA256SUMS.txt covering every payload file (UTF-8 without BOM)
    $payloadNames = @("orcavoice-core.exe", "OrcaVoice.exe", "keywords.txt", "apply-portable-update.ps1", "fetch-models.ps1", "models.lock.json")
    $sumLines = New-Object System.Collections.Generic.List[string]
    foreach ($name in $payloadNames) {
        $fp = Join-Path $stageDir $name
        $hash = (Get-FileHash -LiteralPath $fp -Algorithm SHA256).Hash.ToLowerInvariant()
        $sumLines.Add(("{0}  {1}" -f $hash, $name))
    }
    $sumsPath = Join-Path $stageDir "SHA256SUMS.txt"
    [System.IO.File]::WriteAllLines($sumsPath, $sumLines, (New-Object System.Text.UTF8Encoding($false)))

    if (Test-Path -LiteralPath $OutputZip) {
        Remove-Item -LiteralPath $OutputZip -Force
    }
    Compress-Archive -Path (Join-Path $stageDir "*") -DestinationPath $OutputZip -CompressionLevel Optimal -Force

    $zipHash = (Get-FileHash -LiteralPath $OutputZip -Algorithm SHA256).Hash.ToLowerInvariant()
    $zipShaPath = $OutputZip + ".sha256"
    $zipLeaf = Split-Path -Leaf $OutputZip
    [System.IO.File]::WriteAllText($zipShaPath, ("{0}  {1}`n" -f $zipHash, $zipLeaf), (New-Object System.Text.UTF8Encoding($false)))

    $zipItem = Get-Item -LiteralPath $OutputZip
    $sizeMb = [math]::Round($zipItem.Length / 1MB, 2)
    Write-Host "Portable update package created: $OutputZip ($sizeMb MB)" -ForegroundColor Green
    Write-Host "Package SHA-256: $zipHash ($zipShaPath)" -ForegroundColor Green
    Write-Host "Included files:" -ForegroundColor Cyan
    foreach ($line in $sumLines) {
        Write-Host ("  " + $line)
    }
} finally {
    if (Test-Path -LiteralPath $stageDir) {
        Remove-Item -LiteralPath $stageDir -Recurse -Force -ErrorAction SilentlyContinue
    }
}
