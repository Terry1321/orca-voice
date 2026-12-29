<#
.SYNOPSIS
    Download the optional sound models of v7.1 into <InstallDir>\models.
.DESCRIPTION
    Every file is checked against the size and SHA-256 in models.lock.json, before and after unpacking, and only
    then moved into place. A file that is already right is left alone. A different file of the same name stops the
    script and is never overwritten. OrcaVoice works without these models; their switches then do nothing.
    Without -OwnerFocus: noise removal (0.5 MB) and voice print (28 MB). -OwnerFocus adds VoxLock (73 MB).
.EXAMPLE
    powershell -ExecutionPolicy Bypass -File .\fetch-models.ps1 -InstallDir "D:\Apps\OrcaVoice" -OwnerFocus
#>
param(
    [string]$InstallDir = "",
    [string]$LockFile = "",
    [switch]$OwnerFocus
)

$ErrorActionPreference = "Stop"
$ProgressPreference = "SilentlyContinue"
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

if ([string]::IsNullOrWhiteSpace($InstallDir)) {
    $InstallDir = if (-not [string]::IsNullOrWhiteSpace($env:ORCAVOICE_HOME)) { $env:ORCAVOICE_HOME } else { Join-Path $env:LOCALAPPDATA "OrcaVoice" }
}
if (-not (Test-Path -LiteralPath $InstallDir -PathType Container)) {
    throw "Install folder not found: $InstallDir (pass -InstallDir)"
}
if ([string]::IsNullOrWhiteSpace($LockFile)) {
    $LockFile = @((Join-Path $PSScriptRoot "models.lock.json"), (Join-Path $PSScriptRoot "..\config\models.lock.json")) |
        Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
    if (-not $LockFile) { throw "models.lock.json not found next to this script" }
}
$lock = [System.IO.File]::ReadAllText((Resolve-Path -LiteralPath $LockFile).ProviderPath) | ConvertFrom-Json

# Own SHA-256: Get-FileHash is missing when Windows PowerShell is started from PowerShell 7.
function Test-Published([string]$Path, $Entry) {
    if ((Get-Item -LiteralPath $Path).Length -ne $Entry.bytes) { return $false }
    $sha = [System.Security.Cryptography.SHA256]::Create()
    $stream = [System.IO.File]::OpenRead($Path)
    try { $hash = [BitConverter]::ToString($sha.ComputeHash($stream)).Replace("-", "").ToLowerInvariant() }
    finally { $stream.Dispose(); $sha.Dispose() }
    return $hash -eq $Entry.sha256
}

$models = Join-Path $InstallDir "models"
New-Item -ItemType Directory -Force -Path $models | Out-Null
# On the same drive, so that the last step is a rename.
$work = Join-Path $models (".download-" + [System.Guid]::NewGuid().ToString("N"))
try {
    foreach ($model in $lock.models) {
        if ($model.id -eq "owner_focus" -and -not $OwnerFocus) { continue }
        $missing = @()
        foreach ($file in $model.files) {
            $target = Join-Path $models $file.path
            if (-not (Test-Path -LiteralPath $target)) { $missing += $file; continue }
            if (-not (Test-Published $target $file)) { throw "Another file is already there, nothing was overwritten: $target" }
        }
        if ($missing.Count -eq 0) {
            Write-Host ("ready       {0}" -f $model.id) -ForegroundColor Green
            continue
        }
        Write-Host ("downloading {0} ({1:N1} MB)" -f $model.id, ($model.bytes / 1MB)) -ForegroundColor Cyan
        New-Item -ItemType Directory -Force -Path $work | Out-Null
        $leaf = Split-Path -Leaf $model.url
        $got = Join-Path $work $leaf
        Invoke-WebRequest -UseBasicParsing -Uri ($lock.base_url + "/" + $model.url) -OutFile $got
        if (-not (Test-Published $got $model)) { throw "Download is damaged, nothing was installed: $leaf" }
        if ($leaf -like "*.tar.bz2") {
            & (Join-Path $env:SystemRoot "System32\tar.exe") -xf $got -C $work
            if ($LASTEXITCODE -ne 0) { throw "Unpacking failed: $leaf" }
        }
        foreach ($file in $missing) {
            # Archives hold one folder with the same name as the one below models\speech-denoiser.
            $from = if ($leaf -like "*.tar.bz2") {
                Join-Path (Join-Path $work (Split-Path -Leaf (Split-Path -Parent $file.path))) (Split-Path -Leaf $file.path)
            } else { $got }
            if (-not (Test-Path -LiteralPath $from) -or -not (Test-Published $from $file)) { throw "Unexpected content: $($file.path)" }
            $target = Join-Path $models $file.path
            New-Item -ItemType Directory -Force -Path (Split-Path -Parent $target) | Out-Null
            Move-Item -LiteralPath $from -Destination $target
            Write-Host ("  installed {0}" -f $target) -ForegroundColor Green
        }
    }
} finally {
    if (Test-Path -LiteralPath $work) { Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue }
}
