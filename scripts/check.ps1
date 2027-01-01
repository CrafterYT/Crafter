# Runs every check. Exits with 1 if any of them fails.
# Checks that do not depend on each other run at the same time.

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    # A terminal opened before Rust was installed has no cargo on its PATH yet.
    foreach ($name in 'CARGO_HOME', 'RUSTUP_HOME') {
        $value = [Environment]::GetEnvironmentVariable($name, 'User')
        if ($value) { Set-Item "env:$name" $value }
    }
    if ($env:CARGO_HOME) { $env:Path += ";$env:CARGO_HOME\bin" }
}
# Two builds run side by side, so each gets half of the processors.
$env:CARGO_BUILD_JOBS = [Math]::Max(1, [int]([Environment]::ProcessorCount / 2))

# Each group is a list of steps that must run in order.
$groups = [ordered]@{
    'format'     = @('cargo fmt --all --check')
    'licences'   = @('cargo deny --log-level error check')
    'debug'      = @('cargo clippy --workspace --all-targets --quiet -- -D warnings', 'cargo test --workspace --quiet')
    'release'    = @('cargo build --release --workspace --quiet', 'target\release\crafter-cli.exe --version')
}
$timer = [Diagnostics.Stopwatch]::StartNew()
$jobs = foreach ($name in $groups.Keys) {
    Start-Job -Name $name -ArgumentList $root, $groups[$name] -ScriptBlock {
        param($root, $steps)
        Set-Location $root
        [Console]::OutputEncoding = [Text.Encoding]::UTF8
        foreach ($step in $steps) {
            "> $step"
            cmd /c "$step 2>&1"
            if ($LASTEXITCODE -ne 0) { "exit code $LASTEXITCODE"; throw "failed: $step" }
        }
    }
}
$failed = @()
foreach ($job in $jobs) {
    Wait-Job $job | Out-Null
    Write-Host "`n== $($job.Name)" -ForegroundColor Cyan
    Receive-Job $job -ErrorAction SilentlyContinue | ForEach-Object { Write-Host $_ }
    if ($job.State -ne 'Completed') { $failed += $job.Name }
    Remove-Job $job
}

if ($failed -notcontains 'release') {
    Write-Host "`n== release files" -ForegroundColor Cyan
    $files = Get-ChildItem "$root\target\release\crafter*.exe"
    $files | ForEach-Object { Write-Host ('{0,-18} {1,8:n0} KB' -f $_.Name, ($_.Length / 1KB)) }
    $total = ($files | Measure-Object Length -Sum).Sum / 1MB
    Write-Host ('{0,-18} {1,8:n2} MB of 35 MB' -f 'total', $total)
    if ($total -gt 35) { $failed += 'size budget' }

    # The programs must run without the Visual C++ redistributable.
    $vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
    $dumpbin = & $vswhere -products * -latest -find 'VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe' | Select-Object -First 1
    if ($dumpbin) {
        foreach ($exe in $files) {
            $imports = & $dumpbin /nologo /dependents $exe.FullName
            $bad = $imports | Select-String 'vcruntime|msvcp|ucrtbase|api-ms-win-crt'
            if ($LASTEXITCODE -ne 0 -or $bad) { Write-Host "$($exe.Name): $bad"; $failed += "imports of $($exe.Name)" }
        }
        Write-Host 'imports checked'
    } else { $failed += 'imports (dumpbin was not found)' }
}

Write-Host ("`n{0:n0} s" -f $timer.Elapsed.TotalSeconds)
if ($failed) { Write-Host "FAILED: $($failed -join ', ')" -ForegroundColor Red; exit 1 }
Write-Host 'All checks passed' -ForegroundColor Green
