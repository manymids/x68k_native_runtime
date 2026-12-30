# Build the font guest. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
& python make_script.py
if ($LASTEXITCODE -ne 0) { throw 'script failed' }
& m68k-xelf-gcc.exe -m68000 -O1 -Wall -o ref.x ref.c
if ($LASTEXITCODE -ne 0) { throw 'ref build failed' }
Write-Host 'ref built'
