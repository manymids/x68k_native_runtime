# Build the text VRAM guests. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($name in @('scroll', 'mode', 'console')) {
    & m68k-xelf-gcc.exe -m68000 -O0 -Wall -o "$name.x" "$name.c"
    if ($LASTEXITCODE -ne 0) { throw "$name build failed" }
}
& m68k-xelf-gcc.exe -m68000 -O0 -Wall -DPLAIN -o plain.x console.c
if ($LASTEXITCODE -ne 0) { throw 'plain build failed' }
Write-Host 'text guests built'
