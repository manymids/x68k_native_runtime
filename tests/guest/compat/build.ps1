# Build compat.x (IOCS text conversion, _BOOTINF, _FEVARG).
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;C:\msys64\mingw64\bin;C:\msys64\ucrt64\bin;C:\msys64\usr\bin;C:\Python313;' + $env:PATH
Set-Location $PSScriptRoot
& m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function '-Wa,-I../exec' -o compat.x compat.c ../exec/execcall.S
if ($LASTEXITCODE -ne 0) { throw "compat build failed" }
Remove-Item -ErrorAction SilentlyContinue compat.x.elf
Write-Host "compat built"
