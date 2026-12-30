# Build the guests that call from inside interrupts. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($part in 1..4) {
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function "-DPART=$part" '-Wa,-I../exec' -o "reenter$part.x" reenter.c ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "reenter$part build failed" }
    Remove-Item -ErrorAction SilentlyContinue "reenter$part.x.elf"
    Write-Host "reenter$part built"
}
