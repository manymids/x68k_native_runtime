# Build the guests that measure time. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($name in 'cost1', 'cost2', 'cost3', 'cost4', 'cost5', 'cost6', 'cost7', 'cost8', 'cost9', 'speed', 'ahead', 'nest') {
    $part = if ($name -match '^cost(\d)$') { $Matches[1] } else { '0' }
    & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function "-DPART=$part" '-Wa,-I../exec' -o "$name.x" "$($name -replace '\d$').c" ../exec/execcall.S
    if ($LASTEXITCODE -ne 0) { throw "$name build failed" }
    Remove-Item -ErrorAction SilentlyContinue "$name.x.elf"
    Write-Host "$name built"
}
