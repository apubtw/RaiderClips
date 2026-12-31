$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo build --release --bin RaiderClips
if ($LASTEXITCODE) { throw 'No se pudo compilar RaiderClips' }

New-Item -ItemType Directory -Force -Path payload, dist | Out-Null
Copy-Item target\release\RaiderClips.exe payload\RaiderClips.exe -Force

cargo build --release --bin RaiderClips-Setup
if ($LASTEXITCODE) { throw 'No se pudo compilar el instalador' }

Copy-Item target\release\RaiderClips.exe dist\RaiderClips.exe -Force
Copy-Item target\release\RaiderClips-Setup.exe dist\RaiderClips-Setup.exe -Force
Write-Host "Listo: dist\RaiderClips.exe y dist\RaiderClips-Setup.exe"
