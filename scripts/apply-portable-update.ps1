<#
.SYNOPSIS
    Verify SHA-256 checksums and hot-update an installed OrcaVoice instance while 100% preserving
    settings.json, enrollment\ (wake + 11-command DTW templates), keywords_custom.txt, api_key.dpapi, icons, and models.
.DESCRIPTION
    Workflow:
      1. Strictly verify every entry in SHA256SUMS.txt before touching any installed file.
      2. Back up existing OrcaVoice.exe and orcavoice-core.exe to <InstallDir>\backup-update-<timestamp>\.
      3. Gracefully stop running OrcaVoice.exe / orcavoice-core.exe processes.
      4. Copy new binaries and refresh keywords_cmd.txt, both in the install directory and wherever
         settings.json points: the new table is written first, rows you added yourself are kept after it,
         and the previous file is backed up. -UpdateKeywords writes the shipped table only.
         keywords_custom.txt is never touched.
      5. Cold-launch a single detached resident OrcaVoice.exe instance via explorer.exe (unless -NoLaunch).
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\apply-portable-update.ps1
    powershell -ExecutionPolicy Bypass -File .\apply-portable-update.ps1 -InstallDir "$env:LOCALAPPDATA\OrcaVoice" -UpdateKeywords
#>
param(
    [string]$InstallDir = "",
    [string]$PackageDir = "",
    [switch]$UpdateKeywords,
    [switch]$NoLaunch
)

$ErrorActionPreference = "Stop"

if ([string]::IsNullOrWhiteSpace($PackageDir)) {
    $PackageDir = $PSScriptRoot
}
if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    if (-not [string]::IsNullOrWhiteSpace($env:ORCAVOICE_HOME)) {
        $InstallDir = $env:ORCAVOICE_HOME
    } else {
        $InstallDir = Join-Path $env:LOCALAPPDATA "OrcaVoice"
    }
}

$sumsFile = Join-Path $PackageDir "SHA256SUMS.txt"
if (-not (Test-Path -LiteralPath $sumsFile)) {
    throw "SHA256SUMS.txt not found in $PackageDir. Refusing to apply unverified update."
}

# 1) Strict SHA-256 verification before modifying anything
Write-Host "[1/5] Verifying SHA-256 checksums..." -ForegroundColor Cyan
$lines = Get-Content -LiteralPath $sumsFile -Encoding UTF8 | Where-Object { -not [string]::IsNullOrWhiteSpace($_) }
if ($lines.Count -eq 0) {
    throw "SHA256SUMS.txt is empty."
}

$verified = @{}
foreach ($line in $lines) {
    if ($line -notmatch '^([0-9a-fA-F]{64})\s+\*?(.+)$') {
        throw "Malformed checksum line in SHA256SUMS.txt: $line"
    }
    $expected = $matches[1].ToLowerInvariant()
    $relName = $matches[2].Trim()
    $targetPath = Join-Path $PackageDir $relName
    if (-not (Test-Path -LiteralPath $targetPath)) {
        throw "Missing payload file referenced in SHA256SUMS.txt: $relName"
    }
    $actual = (Get-FileHash -LiteralPath $targetPath -Algorithm SHA256).Hash.ToLowerInvariant()
    if ($actual -ne $expected) {
        throw "SHA-256 mismatch for $relName! Expected=$expected Actual=$actual"
    }
    $verified[$relName] = $targetPath
    Write-Host ("  OK  {0} ({1}...)" -f $relName, $actual.Substring(0, 12)) -ForegroundColor Green
}

foreach ($mustHave in @("OrcaVoice.exe", "orcavoice-core.exe")) {
    if (-not $verified.ContainsKey($mustHave)) {
        throw "SHA256SUMS.txt does not include required binary: $mustHave"
    }
}

New-Item -ItemType Directory -Force -Path $InstallDir | Out-Null
New-Item -ItemType Directory -Force -Path (Join-Path $InstallDir "enrollment\commands") | Out-Null

# 2) Backup existing binaries (NEVER touches settings.json, enrollment\, api_key.dpapi, or icons)
Write-Host "[2/5] Backing up existing binaries..." -ForegroundColor Cyan
$stamp = Get-Date -Format "yyyyMMdd-HHmmss"
$backupDir = Join-Path $InstallDir ("backup-update-" + $stamp)
$backedUp = 0
foreach ($binName in @("OrcaVoice.exe", "orcavoice-core.exe")) {
    $existing = Join-Path $InstallDir $binName
    if (Test-Path -LiteralPath $existing) {
        New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
        Copy-Item -LiteralPath $existing -Destination (Join-Path $backupDir $binName) -Force
        $backedUp++
    }
}
if ($backedUp -gt 0) {
    Write-Host "  Backed up $backedUp file(s) -> $backupDir" -ForegroundColor Green
} else {
    Write-Host "  No previous binaries found (fresh binary install)."
}

# 3) Gracefully stop running OrcaVoice.exe & orcavoice-core.exe
Write-Host "[3/5] Stopping running OrcaVoice processes..." -ForegroundColor Cyan
$procNames = @("OrcaVoice", "orcavoice-core")
foreach ($pn in $procNames) {
    $procs = Get-Process -Name $pn -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        try { $null = $p.CloseMainWindow() } catch { }
    }
}
Start-Sleep -Milliseconds 700
foreach ($pn in $procNames) {
    $procs = Get-Process -Name $pn -ErrorAction SilentlyContinue
    foreach ($p in $procs) {
        try {
            Stop-Process -Id $p.Id -Force -ErrorAction SilentlyContinue
        } catch { }
    }
}
# Wait up to 4 seconds for file handles to release cleanly
$waitDeadline = (Get-Date).AddSeconds(4)
while ((Get-Date) -lt $waitDeadline) {
    $alive = Get-Process -Name $procNames -ErrorAction SilentlyContinue
    if (-not $alive) { break }
    Start-Sleep -Milliseconds 200
}

# 4) Replace binaries while strictly preserving settings.json, enrollment\, keywords_custom.txt, models\, and icons
Write-Host "[4/5] Applying updated binaries to $InstallDir ..." -ForegroundColor Cyan
Copy-Item -LiteralPath $verified["orcavoice-core.exe"] -Destination (Join-Path $InstallDir "orcavoice-core.exe") -Force
Copy-Item -LiteralPath $verified["OrcaVoice.exe"] -Destination (Join-Path $InstallDir "OrcaVoice.exe") -Force

$kwsDir = Join-Path $InstallDir "models\kws-zipformer"
if ($verified.ContainsKey("keywords.txt")) {
    $wakeDst = Join-Path $kwsDir "keywords_wake.txt"
    New-Item -ItemType Directory -Force -Path $kwsDir | Out-Null
    $shouldUpdateWake = $false
    if (-not (Test-Path -LiteralPath $wakeDst)) {
        Copy-Item -LiteralPath $verified["keywords.txt"] -Destination $wakeDst -Force
        Write-Host "  Installed wake keywords -> $wakeDst" -ForegroundColor Green
    } else {
        $existingWake = Get-Content -LiteralPath $wakeDst -Raw -Encoding UTF8 -ErrorAction SilentlyContinue
        if ($UpdateKeywords -or ([string]::IsNullOrEmpty($existingWake)) -or ($existingWake -notmatch '@小冰小冰')) {
            $shouldUpdateWake = $true
        }
        if ($shouldUpdateWake) {
            New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
            Copy-Item -LiteralPath $wakeDst -Destination (Join-Path $backupDir "keywords_wake.txt") -Force
            Copy-Item -LiteralPath $verified["keywords.txt"] -Destination $wakeDst -Force
            Write-Host "  Updated wake keywords_wake.txt (previous copy backed up -> $backupDir)" -ForegroundColor Yellow
        } else {
            Write-Host "  Preserved existing keywords_wake.txt (pass -UpdateKeywords to overwrite)."
        }
    }
}

# Table rows look like `d k ai :2.4 #0.18 @label`; the part before the options identifies the sound.
function Get-KeywordTokens([string]$Row) {
    return (($Row -replace '\s[:#@].*$', '') -replace '\s+', ' ').Trim()
}

function Get-KeywordRows([string]$Path) {
    return @([System.IO.File]::ReadAllLines($Path, [System.Text.Encoding]::UTF8) | ForEach-Object { $_.Trim([char]0xFEFF, ' ', "`t") })
}

# The table the core really loads can be elsewhere: settings.json may name it, or name the models folder.
function Get-ActiveCommandTables([string]$DefaultPath) {
    $tables = @($DefaultPath)
    $settingsFiles = @((Join-Path $InstallDir "settings.json"))
    if (-not [string]::IsNullOrWhiteSpace($env:LOCALAPPDATA)) {
        $settingsFiles += (Join-Path $env:LOCALAPPDATA "OrcaVoice\settings.json")
    }
    foreach ($file in $settingsFiles) {
        if (-not (Test-Path -LiteralPath $file)) { continue }
        try {
            $settings = Get-Content -LiteralPath $file -Raw -Encoding UTF8 | ConvertFrom-Json
        } catch {
            Write-Warning "Could not read $file; only the install directory keyword table is updated from it."
            continue
        }
        $candidate = [string]$settings.kws_cmd_keywords
        if ([string]::IsNullOrWhiteSpace($candidate) -and -not [string]::IsNullOrWhiteSpace([string]$settings.models_dir)) {
            $candidate = Join-Path ([string]$settings.models_dir) "kws-zipformer\keywords_cmd.txt"
        }
        if ([string]::IsNullOrWhiteSpace($candidate) -or -not [System.IO.Path]::IsPathRooted($candidate)) { continue }
        # Personal and generated files are never a base table.
        if ((Split-Path -Leaf $candidate) -in @("keywords_custom.txt", "keywords_cmd.merged.txt")) { continue }
        if (Test-Path -LiteralPath $candidate) { $tables += [System.IO.Path]::GetFullPath($candidate) }
    }
    return @($tables | Sort-Object -Unique)
}

if ($verified.ContainsKey("keywords_cmd.txt")) {
    $shipped = Get-KeywordRows $verified["keywords_cmd.txt"]
    $known = @{}
    foreach ($row in $shipped) {
        if ($row -and -not $row.StartsWith("#")) { $known[(Get-KeywordTokens $row)] = $true }
    }
    New-Item -ItemType Directory -Force -Path $kwsDir | Out-Null
    $backupIndex = 0
    foreach ($table in (Get-ActiveCommandTables (Join-Path $kwsDir "keywords_cmd.txt"))) {
        $rows = @($shipped)
        $kept = @()
        $current = @()
        if (Test-Path -LiteralPath $table) {
            $current = Get-KeywordRows $table
            if (-not $UpdateKeywords) {
                $kept = @($current | Where-Object { $_ -and -not $_.StartsWith("#") -and -not $known.ContainsKey((Get-KeywordTokens $_)) })
                $rows += $kept
            }
            if (($rows -join "`n").Trim() -ceq ($current -join "`n").Trim()) {
                Write-Host "  Command keywords already current -> $table" -ForegroundColor Green
                continue
            }
            New-Item -ItemType Directory -Force -Path $backupDir | Out-Null
            $backupName = if ($backupIndex -eq 0) { "keywords_cmd.txt" } else { "keywords_cmd.$backupIndex.txt" }
            $backupIndex++
            Copy-Item -LiteralPath $table -Destination (Join-Path $backupDir $backupName) -Force
        }
        [System.IO.File]::WriteAllText($table, (($rows -join "`n").Trim() + "`n"), (New-Object System.Text.UTF8Encoding($false)))
        Write-Host "  Updated command keywords -> $table ($($kept.Count) of your own rows kept)" -ForegroundColor Green
    }
}
Write-Host "  Preserved settings.json, enrollment\ (wake + commands), keywords_custom.txt, api_key.dpapi, and app icon." -ForegroundColor Green

# 5) Detached single-instance cold launch via explorer.exe
if (-not $NoLaunch) {
    Write-Host "[5/5] Cold-launching OrcaVoice via explorer.exe..." -ForegroundColor Cyan
    $installedUi = Join-Path $InstallDir "OrcaVoice.exe"
    Start-Process -FilePath "explorer.exe" -ArgumentList ('"' + $installedUi + '"')
    Write-Host "OrcaVoice portable update complete and launched." -ForegroundColor Green
} else {
    Write-Host "[5/5] Skipped auto-launch (-NoLaunch specified)." -ForegroundColor Yellow
    Write-Host "OrcaVoice portable update complete." -ForegroundColor Green
}
