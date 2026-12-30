# Build the guests of the calls M3 had not. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($part in 1..9) {
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function "-DPART=$part" '-Wa,-I../exec' -o "more$part.x" more.c ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "more$part build failed" }
    Remove-Item -ErrorAction SilentlyContinue "more$part.x.elf"
    Write-Host "more$part built"
}
