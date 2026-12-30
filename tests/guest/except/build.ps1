# Assemble the exception guests and wrap each text image in an HU header.
$ErrorActionPreference = 'Stop'
$bin = 'E:\windows_x68k_mcp\tools\elf2x68k\m68k-xelf\bin'
$as = Join-Path $bin 'm68k-xelf-as.exe'
$ld = Join-Path $bin 'm68k-xelf-ld.exe'
$objcopy = Join-Path $bin 'm68k-xelf-objcopy.exe'
Set-Location $PSScriptRoot
foreach ($name in @('vectors', 'fe_hle', 'fe_double', 'priv', 'addr', 'bus', 'div0', 'chk', 'trapv', 'priv_go', 'trap0', 'trap2', 'trap8', 'aline', 'illegal', 'fline', 'stop')) {
    $obj = Join-Path $PSScriptRoot "$name.o"
    $elf = Join-Path $PSScriptRoot "$name.elf"
    $raw = Join-Path $PSScriptRoot "$name.bin"
    & $as -m68000 -o $obj (Join-Path $PSScriptRoot "$name.S")
    if ($LASTEXITCODE -ne 0) { throw "as failed: $name" }
    & $ld -Ttext=0 -e _start -o $elf $obj
    if ($LASTEXITCODE -ne 0) { throw "ld failed: $name" }
    & $objcopy -O binary -j .text $elf $raw
    if ($LASTEXITCODE -ne 0) { throw "objcopy failed: $name" }
    $text = [System.IO.File]::ReadAllBytes($raw)
    if ($text.Length -gt 65535) { throw "text too long: $name" }
    $header = New-Object byte[] 64
    $header[0] = 0x48
    $header[1] = 0x55
    $header[12] = [byte](($text.Length -shr 24) -band 255)
    $header[13] = [byte](($text.Length -shr 16) -band 255)
    $header[14] = [byte](($text.Length -shr 8) -band 255)
    $header[15] = [byte]($text.Length -band 255)
    $out = New-Object byte[] (64 + $text.Length)
    [System.Buffer]::BlockCopy($header, 0, $out, 0, 64)
    [System.Buffer]::BlockCopy($text, 0, $out, 64, $text.Length)
    [System.IO.File]::WriteAllBytes((Join-Path $PSScriptRoot "$name.x"), $out)
    Remove-Item $obj, $elf, $raw
}
Write-Host 'exception guests built'
