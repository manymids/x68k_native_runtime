# Build SHOOTER.X, and start it in XNR with -Run.
#   powershell -ExecutionPolicy Bypass -File build.ps1 -Run
param(
    [switch]$Run,
    [string]$Toolchain = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin',
    [string]$Msys = 'C:\msys64',
    [string]$Xnr = (Join-Path $PSScriptRoot '..\..\target\windows\xnr-window.exe')
)
$ErrorActionPreference = 'Stop'
# The linker of elf2x68k needs bash and python3 (here from MSYS2).
$oldPath = $env:PATH
$env:PATH = "$Toolchain;$Msys\mingw64\bin;$Msys\usr\bin;$oldPath"
Push-Location -LiteralPath $PSScriptRoot
try {
    New-Item -ItemType Directory -Force build | Out-Null
    & m68k-xelf-gcc.exe -m68000 -O2 -Wall -o build/SHOOTER.X main.c -lx68kiocs -lx68kdos
    if ($LASTEXITCODE -ne 0) { throw 'build failed' }
    Remove-Item -ErrorAction SilentlyContinue build/SHOOTER.X.elf
    Write-Host 'built: build\SHOOTER.X'
} finally {
    Pop-Location
    $env:PATH = $oldPath
}
if ($Run) {
    $disk = Join-Path $PSScriptRoot 'build'
    Start-Process -FilePath (Resolve-Path -LiteralPath $Xnr).Path -ArgumentList "--run --drive `"$disk`" SHOOTER.X"
}
