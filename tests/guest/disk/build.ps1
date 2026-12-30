# Build the disk guests. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($name in 'files', 'full', 'raw', 'sectors', 'broken', 'control') {
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function '-Wa,-I../exec' -o "$name.x" "$name.c" ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "$name build failed" }
    Remove-Item -ErrorAction SilentlyContinue "$name.x.elf"
    Write-Host "$name built"
}
# The same source for a FAT of 16 bits and one of 12.
foreach ($build in @(@('hard', '-DWIDE'), @('hard12', '-DNARROW'))) {
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function $build[1] '-Wa,-I../exec' -o "$($build[0]).x" hard.c ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "$($build[0]) build failed" }
    Remove-Item -ErrorAction SilentlyContinue "$($build[0]).x.elf"
    Write-Host "$($build[0]) built"
}
