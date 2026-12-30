# Build the file guest. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
& m68k-xelf-gcc.exe -m68000 -O1 -Wall -o files.x files.c
if ($LASTEXITCODE -ne 0) { throw 'files build failed' }
Write-Host 'files built'
& m68k-xelf-gcc.exe -m68000 -O1 -Wno-unused-function '-Wa,-I../exec' -o names.x names.c ../exec/execcall.S
if ($LASTEXITCODE -ne 0) { throw 'names build failed' }
Write-Host 'names built'
