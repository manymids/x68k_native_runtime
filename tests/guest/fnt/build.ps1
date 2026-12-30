# Build the _FNTADR guest. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
& m68k-xelf-gcc.exe -m68000 -O0 -Wall -o fntp.x fntp.c
if ($LASTEXITCODE -ne 0) { throw 'fntp build failed' }
Write-Host 'fntp built'
