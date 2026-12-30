# Build the guests of W6.2. m68k-xelf-gcc runs its linker through bash.
$ErrorActionPreference = 'Stop'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
foreach ($guest in @(@('hooks', 3), @('resident', 3), @('keys', 5), @('traps', 1), @('files', 2), @('edit', 1), @('busy', 1), @('outer', 1), @('nested', 1), @('launch', 1))) {
    $name = $guest[0]
    foreach ($part in 1..$guest[1]) {
        & m68k-xelf-gcc.exe -m68000 -O1 -std=gnu99 -Wno-unused-function "-DPART=$part" '-Wa,-I../exec' -o "$name$part.x" "$name.c" ../exec/execcall.S
        if ($LASTEXITCODE -ne 0) { throw "$name$part build failed" }
        Remove-Item -ErrorAction SilentlyContinue "$name$part.x.elf"
        Write-Host "$name$part built"
    }
}
