$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo build --release --bin ClipLocal
if ($LASTEXITCODE) { throw 'No se pudo compilar ClipLocal' }

New-Item -ItemType Directory -Force -Path payload, dist | Out-Null
Copy-Item target\release\ClipLocal.exe payload\ClipLocal.exe -Force

cargo build --release --bin ClipLocal-Setup
if ($LASTEXITCODE) { throw 'No se pudo compilar el instalador' }

Copy-Item target\release\ClipLocal.exe dist\ClipLocal.exe -Force
Copy-Item target\release\ClipLocal-Setup.exe dist\ClipLocal-Setup.exe -Force
Write-Host "Listo: dist\ClipLocal.exe y dist\ClipLocal-Setup.exe"
