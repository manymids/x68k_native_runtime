# Build the library, SAMPLE.X and CHECK.X. -Run starts the sample in XNR (68030 at 25 MHz).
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
$oldPath = $env:PATH
$env:PATH = "$Toolchain;$Msys\mingw64\bin;$Msys\usr\bin;$oldPath"
Push-Location -LiteralPath $PSScriptRoot
try {
    New-Item -ItemType Directory -Force build | Out-Null
    # libserenity.a runs on every CPU; libserenity020.a needs a 68020 or later and is faster
    foreach ($kind in @(@{ tail = ''; cpu = @('-m68000') }, @{ tail = '020'; cpu = @('-m68020', '-msoft-float') })) {
        $tail = $kind.tail
        $flags = $kind.cpu
        $objects = foreach ($name in 'core', 'model', 'scene', 'sprite') {
            & m68k-xelf-gcc.exe @flags -O2 -Wall -Wextra -c -o "build/$name$tail.o" "src/$name.c"
            if ($LASTEXITCODE -ne 0) { throw "$name.c failed" }
            "build/$name$tail.o"
        }
        Remove-Item -ErrorAction SilentlyContinue "build/libserenity$tail.a"
        & m68k-xelf-ar.exe rcs "build/libserenity$tail.a" @objects
        if ($LASTEXITCODE -ne 0) { throw 'the library failed' }
        foreach ($name in 'sample', 'check') {
            $out = "build/$($name.ToUpper())$tail.X"
            & m68k-xelf-gcc.exe @flags -O2 -Wall -o $out "sample/$name.c" -Lbuild "-lserenity$tail" -lx68kiocs -lx68kdos
            if ($LASTEXITCODE -ne 0) { throw "$name.c failed" }
            Remove-Item -ErrorAction SilentlyContinue "$out.elf"
        }
    }
    Write-Host 'built: libserenity.a, SAMPLE.X, CHECK.X and the 020 versions in build'
} finally {
    Pop-Location
    $env:PATH = $oldPath
}
if ($Run) {
    $program = if ([int]$Cpu -ge 68020) { 'SAMPLE020.X' } else { 'SAMPLE.X' }
    $disk = Join-Path $PSScriptRoot 'build'
    Start-Process -FilePath (Resolve-Path -LiteralPath $Xnr).Path -ArgumentList "--run --cpu $Cpu --clock $Clock --ext sylvia,olivia --drive `"$disk`" $program"
}
