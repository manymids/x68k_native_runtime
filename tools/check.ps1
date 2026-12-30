# Quality gate (spec 16.3). Run from anywhere; exits non-zero on the first failure.
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

$python = if (Get-Command python -ErrorAction SilentlyContinue) {
    'python'
} elseif (Get-Command py -ErrorAction SilentlyContinue) {
    'py'
} else {
    throw 'Neither python nor py was found in PATH'
}

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$steps = @(
    @('cargo', 'fmt', '--all', '--', '--check'),
    @('cargo', 'clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'),
    @('cargo', 'test', '--workspace', '--locked'),
    @('cargo', 'build', '--workspace', '--release', '--locked'),
    @($python, 'tools/windows/build.py', '--test'),
    @($python, 'tools/android/test.py', "$target/debug/xnr.exe"),
    @($python, 'tools/fuzz/run.py', "$target/debug/xnr.exe"),
    @($python, 'tools/licenses.py', '--check'),
    @($python, 'tools/check_dist.py')
)

foreach ($step in $steps) {
    Write-Host ">> $($step -join ' ')"
    & $step[0] $step[1..($step.Length - 1)]
    if ($LASTEXITCODE -ne 0) {
        Write-Host "FAILED: $($step -join ' ')" -ForegroundColor Red
        exit $LASTEXITCODE
    }
}
Write-Host 'All quality gates passed.' -ForegroundColor Green
