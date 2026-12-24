#Requires -Version 5.1
$ErrorActionPreference = "Stop"

$Repo = "aunysillyme-dev/aurascribe"
$InstallDir = if ($env:AURASCRIBE_INSTALL_DIR) { $env:AURASCRIBE_INSTALL_DIR } else { Join-Path $HOME ".local\bin" }
$Version = if ($env:AURASCRIBE_VERSION) { $env:AURASCRIBE_VERSION } else { "latest" }

if ($Version -eq "latest") {
  $Base = "https://github.com/$Repo/releases/latest/download"
} elseif ($Version -match '^v?[0-9]+\.[0-9]+\.[0-9]+$') {
  $Tag = "v" + ($Version -replace '^v', '')
  $Base = "https://github.com/$Repo/releases/download/$Tag"
} else {
  throw "Expected AURASCRIBE_VERSION=latest or a release like v0.2.0"
}

$Arch = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
if ($Arch -notin @("X64", "Arm64")) {
  throw "No prebuilt Windows binary for $Arch. Build from source with: cargo install --locked --git https://github.com/$Repo aurascribe-cli"
}

$Target = "x86_64-pc-windows-msvc"
$File = "aurascribe-$Target.zip"
$Tmp = Join-Path ([System.IO.Path]::GetTempPath()) ("aurascribe-install-" + [System.Guid]::NewGuid().ToString("N"))
New-Item -ItemType Directory -Path $Tmp -Force | Out-Null

try {
  $ZipPath = Join-Path $Tmp $File
  $SumPath = Join-Path $Tmp "$File.sha256"

  Write-Host "Downloading $File ($Version)..."
  Invoke-WebRequest -Uri "$Base/$File" -OutFile $ZipPath -UseBasicParsing
  Invoke-WebRequest -Uri "$Base/$File.sha256" -OutFile $SumPath -UseBasicParsing

  $Expected = ((Get-Content $SumPath -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
  $Actual = (Get-FileHash $ZipPath -Algorithm SHA256).Hash.ToLowerInvariant()
  if ($Actual -ne $Expected) {
    throw "Invalid checksum for $File (expected $Expected, got $Actual)"
  }

  $ExtractDir = Join-Path $Tmp "extract"
  Expand-Archive -Path $ZipPath -DestinationPath $ExtractDir -Force
  $ExePath = Join-Path $ExtractDir "aurascribe.exe"
  if (-not (Test-Path $ExePath)) {
    throw "aurascribe.exe not found inside $File"
  }

  & $ExePath --version
  if ($LASTEXITCODE -ne 0) {
    throw "Downloaded binary failed self-check"
  }

  New-Item -ItemType Directory -Path $InstallDir -Force | Out-Null
  $Dest = Join-Path $InstallDir "aurascribe.exe"
  Copy-Item -Path $ExePath -Destination $Dest -Force
  Write-Host "Installed aurascribe to $Dest"

  $UserPath = [Environment]::GetEnvironmentVariable("Path", "User")
  $Entries = if ($UserPath) { $UserPath -split ';' } else { @() }
  if ($Entries -notcontains $InstallDir) {
    $NewPath = if ($UserPath) { "$InstallDir;$UserPath" } else { $InstallDir }
    [Environment]::SetEnvironmentVariable("Path", $NewPath, "User")
    $env:Path = "$InstallDir;$env:Path"
    Write-Host "Added $InstallDir to your user PATH. Open a new terminal if needed."
  }
} finally {
  Remove-Item -Path $Tmp -Recurse -Force -ErrorAction SilentlyContinue
}
