# Build the hardware guests. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($name in 'devices', 'calls', 'define', 'real', 'video', 'chain', 'stack', 'long', 'direct', 'map', 'gaps', 'joined', 'console', 'halves', 'clip') {
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function '-Wa,-I../exec' -o "$name.x" "$name.c" ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "$name build failed" }
    Remove-Item -ErrorAction SilentlyContinue "$name.x.elf"
    Write-Host "$name built"
}
