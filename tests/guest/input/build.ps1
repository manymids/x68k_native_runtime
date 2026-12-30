# Build the input guest. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
& m68k-xelf-gcc.exe -m68000 -O1 -Wall -o input.x input.c
if ($LASTEXITCODE -ne 0) { throw 'input build failed' }
Write-Host 'input built'
& m68k-xelf-gcc.exe -m68000 -O1 -Wall -o wait.x wait.c
if ($LASTEXITCODE -ne 0) { throw 'wait build failed' }
