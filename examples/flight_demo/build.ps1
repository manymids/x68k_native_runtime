# Build FLIGHT.X, and start it in XNR with -Run (68030 at 25 MHz).
#   powershell -ExecutionPolicy Bypass -File build.ps1 -Run
param(
    [switch]$Run,
    [string]$Cpu = "68030",
    [int]$Clock = 25,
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
    $library = (Get-ChildItem ../serenity_lib/src/*.c).Name | ForEach-Object { "../serenity_lib/src/$_" }
    & m68k-xelf-gcc.exe -m68020 -msoft-float -O2 -Wall -I../serenity_lib -o build/FLIGHT.X main.c models.c @library -lx68kiocs -lx68kdos
    if ($LASTEXITCODE -ne 0) { throw 'build failed' }
    Remove-Item -ErrorAction SilentlyContinue build/FLIGHT.X.elf
    Write-Host 'built: build\FLIGHT.X'
} finally {
    Pop-Location
    $env:PATH = $oldPath
}
if ($Run) {
    $disk = Join-Path $PSScriptRoot 'build'
    Start-Process -FilePath (Resolve-Path -LiteralPath $Xnr).Path -ArgumentList "--run --cpu $Cpu --clock $Clock --ext sylvia,olivia --drive `"$disk`" FLIGHT.X"
}
