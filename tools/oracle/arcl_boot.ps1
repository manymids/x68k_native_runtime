# Boot the arcl_windows_x68k oracle headless under the XNR baseline configuration.
# Each frame count runs from a fresh system directory (no SRAM) and a copy of the disk,
# because the emulator rewrites sram.dat and the disk image on exit.
param(
    [Parameter(Mandatory = $true)][string]$Disk,
    [Parameter(Mandatory = $true)][string]$Out,
    [int[]]$Frames = @(600, 1500, 3000),
    [string]$Exe,
    [string]$IplRom,
    [string]$CgRom
)
$ErrorActionPreference = 'Stop'
# 2026-01-01 00:00:00 UTC, same as XEiJ/Goose headless; needs patches/arcl-rtc-fixed-epoch.patch.
$env:PX68K_RTC_EPOCH = '1767225600'
$root = Split-Path (Split-Path $MyInvocation.MyCommand.Path)
$root = Split-Path $root
if (-not $Exe) { $Exe = Join-Path $root '.oracle\arcl-build-nomcry\arcl_windows_x68k.exe' }
if (-not $IplRom) { $IplRom = Join-Path $root 'keropi\IPLROMXV.DAT' }
if (-not $CgRom) { $CgRom = Join-Path $root 'keropi\cgrom.dat' }
New-Item -ItemType Directory -Force $Out | Out-Null
$Out = (Resolve-Path $Out).Path

foreach ($f in $Frames) {
    $work = Join-Path ([IO.Path]::GetTempPath()) ("arcl_" + [Guid]::NewGuid().ToString('N'))
    New-Item -ItemType Directory (Join-Path $work 'sys\keropi') | Out-Null
    try {
        Copy-Item $IplRom (Join-Path $work 'sys\keropi\iplrom.dat')
        Copy-Item $CgRom (Join-Path $work 'sys\keropi\cgrom.dat')
        $d = Join-Path $work (Split-Path $Disk -Leaf)
        Copy-Item $Disk $d
        $png = Join-Path $Out "arcl_f$f.png"
        $p = Start-Process -FilePath $Exe -NoNewWindow -PassThru -ArgumentList @(
            '--no-window', '--system-dir', (Join-Path $work 'sys'),
            '--dump-frame', $png, '--dump-after-frames', "$f", $d)
        if (-not $p.WaitForExit(120000)) { $p.Kill(); throw "timeout at frame $f" }
        [pscustomobject]@{ frame = $f; png = $png; md5 = (Get-FileHash $png -Algorithm MD5).Hash }
    }
    finally {
        Remove-Item $work -Recurse -Force -ErrorAction SilentlyContinue
    }
}
