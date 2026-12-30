# Build the guests that measure speed. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($part in 1, 2) {
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function "-DPART=$part" '-Wa,-I../exec' -o "draw$part.x" draw.c ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "draw$part build failed" }
    Remove-Item -ErrorAction SilentlyContinue "draw$part.x.elf"
    Write-Host "draw$part built"
}
