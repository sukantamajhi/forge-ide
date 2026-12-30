# Builds the release exe and the installer: dist\Bracer-Setup-<version>.exe
# Needs Inno Setup 6 (winget install JRSoftware.InnoSetup).
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

cargo build --release -p forge-app
if ($LASTEXITCODE -ne 0) { throw "cargo build failed" }

# The version lives in Cargo.toml only.
$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value

$iscc = @(
  "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe",
  "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
  "$env:ProgramFiles\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 not found. Run: winget install JRSoftware.InnoSetup" }

& $iscc "/DAppVersion=$version" "$PSScriptRoot\bracer.iss"
if ($LASTEXITCODE -ne 0) { throw "installer build failed" }
Get-ChildItem "$root\dist\Bracer-Setup-$version.exe" | Select-Object Name, @{n="MB";e={[math]::Round($_.Length/1MB,1)}}
