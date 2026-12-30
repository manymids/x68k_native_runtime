# Build the memory guest. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
& m68k-xelf-gcc.exe -m68000 -O1 -Wall -o mem.x mem.c
if ($LASTEXITCODE -ne 0) { throw 'mem build failed' }
Write-Host 'mem built'
