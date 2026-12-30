# Build the attribution probes with m68k-xelf. Outputs sit next to the sources.
$ErrorActionPreference = 'Stop'
$gcc = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin\m68k-xelf-gcc.exe'
$env:PATH = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin;' + $env:PATH
Set-Location $PSScriptRoot
$out = @{ p_guest = 'pguest'; p_nest = 'pnest'; p_child = 'pchild'; p_exec = 'pexec'; p_irq = 'pirq'; p_cb = 'pcb' }
foreach ($name in $out.Keys) {
    & $gcc -m68000 -O0 -Wall -o "$($out[$name]).x" "$name.c"
    if ($LASTEXITCODE -ne 0) { throw "build failed: $name" }
}
Write-Host 'probes built'
