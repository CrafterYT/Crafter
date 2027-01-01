# Measures the window: start time, memory and processor use.
#   scripts\measure.ps1                 on this PC as it is
#   scripts\measure.ps1 -Weak           simulates a weak PC: two logical processors and
#                                       drawing without the graphics card
# Needs: cargo build --release --workspace --bins --example demo

param([switch]$Weak, [int]$Seconds = 10)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
Add-Type -Namespace Crafter -Name Win -MemberDefinition @'
[DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr window, int command);
[DllImport("user32.dll")] public static extern bool PostMessage(IntPtr window, int message, IntPtr a, IntPtr b);
'@
if ($Weak) { $env:SLINT_BACKEND = 'winit-software' } else { Remove-Item env:SLINT_BACKEND -ErrorAction SilentlyContinue }

function Start-Window([string]$exe, [string[]]$options) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    $start = @{ FilePath = $exe; PassThru = $true; RedirectStandardOutput = "$env:TEMP\crafter-measure.txt" }
    if ($options) { $start.ArgumentList = $options }
    $program = Start-Process @start
    # Two processors that do not share a core.
    if ($Weak) { $program.ProcessorAffinity = 5 }
    while (-not $program.HasExited) {
        $program.Refresh()
        if ($program.MainWindowTitle -eq 'Crafter') { break }
        Start-Sleep -Milliseconds 5
    }
    # Kept, because Windows names a hidden helper window once this one is minimised.
    [pscustomobject]@{ Program = $program; Handle = $program.MainWindowHandle; Ms = $watch.ElapsedMilliseconds }
}

function Measure-Use($program, [string]$name) {
    Start-Sleep -Seconds 3
    $program.Refresh()
    $before = $program.TotalProcessorTime
    $watch = [Diagnostics.Stopwatch]::StartNew()
    Start-Sleep -Seconds $Seconds
    $program.Refresh()
    $cpu = ($program.TotalProcessorTime - $before).TotalMilliseconds / $watch.ElapsedMilliseconds * 100
    [pscustomobject]@{
        Measure       = $name
        'CPU %'       = [Math]::Round($cpu, 1)
        'Working MB'  = [Math]::Round($program.WorkingSet64 / 1MB)
        'Private MB'  = [Math]::Round($program.PrivateMemorySize64 / 1MB)
    }
}

function Stop-Window($window) {
    [void][Crafter.Win]::PostMessage($window.Handle, 0x10, 0, 0) # WM_CLOSE
    if (-not $window.Program.WaitForExit(10000)) { $window.Program.Kill(); throw 'The window did not close.' }
}

$demo = "$root\target\release\examples\demo.exe"
$starts = 1..5 | ForEach-Object {
    $window = Start-Window $demo @('sidebar')
    Start-Sleep -Milliseconds 300
    Stop-Window $window
    $window.Ms
}
"Start to window, ms: $($starts -join ', ')"

$options = @('auto'); if ($Weak) { $options += 'lean' }
$moving = $options + $(if ($Weak) { 'lite' } else { 'balanced' })
$rows = @()
$window = Start-Window $demo $moving
$rows += Measure-Use $window.Program 'Home, moving orb'
[void][Crafter.Win]::ShowWindow($window.Handle, 6)
$rows += Measure-Use $window.Program 'Minimised'
Stop-Window $window
$window = Start-Window $demo ($options + 'still')
$rows += Measure-Use $window.Program 'Home, still orb'
Stop-Window $window
$window = Start-Window $demo ($moving + 'stream')
$rows += Measure-Use $window.Program 'Home, 100 events a second'
Stop-Window $window
$rows | Format-Table -AutoSize | Out-String
$last = Get-Content "$env:TEMP\crafter-measure.txt" -Encoding utf8 | Select-String 'window closed'
'Last window: ' + ($last -replace '\x1b\[\d*m' -replace '.*stats=')
