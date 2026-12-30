# Build the _B_LOCATE guest. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
& m68k-xelf-gcc.exe -m68000 -O0 -Wall -o locp.x locp.c
if ($LASTEXITCODE -ne 0) { throw 'locp build failed' }
Write-Host 'locp built'
