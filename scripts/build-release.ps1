# Builds Windows release artifacts for CableDrive into release/:
#   CableDrive-Setup-<version>.exe      Designed installer with embedded payload
#   CableDrive-<version>-portable.exe   Standalone portable executable
#   SHA256SUMS.txt                      SHA-256 checksums for all artifacts
#
# Usage (PowerShell 5.1+):
#   powershell -ExecutionPolicy Bypass -File scripts/build-release.ps1

$ErrorActionPreference = "Stop"

# Strip stray quotes from PATH entries so Cargo and Tauri CLI lookup never fails.
$env:PATH = ($env:PATH -replace '"', '')

$root = Split-Path -Parent $PSScriptRoot

function Get-CargoPackageVersion([string]$CargoPath) {
  $inPackage = $false
  foreach ($line in (Get-Content -LiteralPath $CargoPath)) {
    $trimmed = $line.Trim()
    if ($trimmed -match '^\[(.+)\]$') {
      $inPackage = ($Matches[1] -eq "package")
      continue
    }
    if ($inPackage -and $trimmed -match '^version\s*=\s*"([^"]+)"') {
      return $Matches[1]
    }
  }
  throw "Could not find [package] version in $CargoPath"
}

function Invoke-Native([string]$Label, [scriptblock]$Command) {
  Write-Host "==> $Label"
  & $Command
  if ($LASTEXITCODE -ne 0) {
    throw "$Label failed with exit code $LASTEXITCODE"
  }
}

$packageJsonPath = Join-Path $root "package.json"
$tauriConfPath = Join-Path $root "src-tauri\tauri.conf.json"
$tauriCargoPath = Join-Path $root "src-tauri\Cargo.toml"
$installerCargoPath = Join-Path $root "installer\Cargo.toml"

$packageVersion = (Get-Content -Raw -LiteralPath $packageJsonPath | ConvertFrom-Json).version
$version = (Get-Content -Raw -LiteralPath $tauriConfPath | ConvertFrom-Json).version
$tauriCargoVersion = Get-CargoPackageVersion $tauriCargoPath
$installerCargoVersion = Get-CargoPackageVersion $installerCargoPath

if ($packageVersion -ne $version) {
  throw "Version mismatch: package.json is $packageVersion, src-tauri/tauri.conf.json is $version"
}
if ($tauriCargoVersion -ne $version) {
  throw "Version mismatch: src-tauri/Cargo.toml is $tauriCargoVersion, src-tauri/tauri.conf.json is $version"
}
if ($installerCargoVersion -ne $version) {
  throw "Version mismatch: installer/Cargo.toml is $installerCargoVersion, src-tauri/tauri.conf.json is $version"
}

Write-Host "Building CableDrive release v$version"

Push-Location $root
try {
  Invoke-Native "Build frontend (npm run build)" { npm run build }
  Invoke-Native "Build CableDrive app (release with embedded frontend)" { cargo build --release --locked --features custom-protocol --manifest-path $tauriCargoPath }
} finally {
  Pop-Location
}

$appExe = Join-Path $root "src-tauri\target\release\cabledrive.exe"
if (-not (Test-Path -LiteralPath $appExe)) {
  throw "Expected release binary not found at $appExe"
}

$installerDir = Join-Path $root "installer"
$setupExe = Join-Path $installerDir "target\release\cabledrive-setup.exe"

Push-Location $installerDir
try {
  Remove-Item Env:CABLEDRIVE_STAGING -ErrorAction SilentlyContinue
  Invoke-Native "Build CableDrive uninstaller (release)" { cargo build --release --locked --manifest-path $installerCargoPath }
} finally {
  Pop-Location
}

if (-not (Test-Path -LiteralPath $setupExe)) {
  throw "Expected uninstaller binary not found at $setupExe"
}

$stagingDir = Join-Path $installerDir "target\staging"
if (Test-Path -LiteralPath $stagingDir) {
  Remove-Item -LiteralPath $stagingDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $stagingDir | Out-Null
Copy-Item -LiteralPath $appExe -Destination (Join-Path $stagingDir "CableDrive.exe")
Copy-Item -LiteralPath $setupExe -Destination (Join-Path $stagingDir "Uninstall CableDrive.exe")
Copy-Item -LiteralPath (Join-Path $root "LICENSE") -Destination (Join-Path $stagingDir "LICENSE.txt")

Push-Location $installerDir
try {
  $env:CABLEDRIVE_STAGING = $stagingDir
  Invoke-Native "Build CableDrive Setup installer (release)" { cargo build --release --locked --manifest-path $installerCargoPath }
} finally {
  Remove-Item Env:CABLEDRIVE_STAGING -ErrorAction SilentlyContinue
  Pop-Location
}

$releaseDir = Join-Path $root "release"
if (Test-Path -LiteralPath $releaseDir) {
  Remove-Item -LiteralPath $releaseDir -Recurse -Force
}
New-Item -ItemType Directory -Force -Path $releaseDir | Out-Null

$setupArtifact = "CableDrive-Setup-$version.exe"
$portableArtifact = "CableDrive-$version-portable.exe"
Copy-Item -LiteralPath $setupExe -Destination (Join-Path $releaseDir $setupArtifact)
Copy-Item -LiteralPath $appExe -Destination (Join-Path $releaseDir $portableArtifact)

$artifactFiles = Get-ChildItem -LiteralPath $releaseDir -File | Sort-Object Name
$sumLines = @()
$tableRows = @()

foreach ($file in $artifactFiles) {
  $digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $file.FullName).Hash.ToLowerInvariant()
  $sumLines += "$digest  $($file.Name)"
  $tableRows += [PSCustomObject]@{
    Name = $file.Name
    SizeMb = ("{0:N2}" -f ($file.Length / 1MB))
    Sha256 = $digest
  }
}

$sumsPath = Join-Path $releaseDir "SHA256SUMS.txt"
$utf8NoBom = New-Object System.Text.UTF8Encoding($false)
[System.IO.File]::WriteAllText($sumsPath, ($sumLines -join "`n") + "`n", $utf8NoBom)

$sumsDigest = (Get-FileHash -Algorithm SHA256 -LiteralPath $sumsPath).Hash.ToLowerInvariant()
$sumsSizeMb = ("{0:N2}" -f ((Get-Item -LiteralPath $sumsPath).Length / 1MB))
$tableRows += [PSCustomObject]@{
  Name = "SHA256SUMS.txt"
  SizeMb = $sumsSizeMb
  Sha256 = $sumsDigest
}

Write-Host ""
Write-Host ("{0,-34} {1,9}  {2}" -f "Artifact", "Size (MB)", "SHA-256")
Write-Host ("{0,-34} {1,9}  {2}" -f ("-" * 34), ("-" * 9), ("-" * 64))
foreach ($row in $tableRows) {
  Write-Host ("{0,-34} {1,9}  {2}" -f $row.Name, $row.SizeMb, $row.Sha256)
}
