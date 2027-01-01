# Builds the portable zip in target\package and starts it once from a new folder.
#   scripts\package.ps1             builds first
#   scripts\package.ps1 -NoBuild    packs the last release build
#   scripts\package.ps1 -Installer  also builds the installer; needs Inno Setup 6

param([switch]$NoBuild, [switch]$Installer)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$release = "$root\target\release"
if (-not $NoBuild) {
    Push-Location $root
    try { cargo build --release -p crafter -p crafter-cli -p crafter-hook -p crafter-mcp } finally { Pop-Location }
    if ($LASTEXITCODE -ne 0) { throw 'The release build failed.' }
}
$version = ((& "$release\crafter-cli.exe" --version) -split ' ')[-1]
$package = "$root\target\package"
$folder = "$package\Crafter"
if (Test-Path $package) { Remove-Item $package -Recurse -Force }
New-Item -ItemType Directory "$folder\bin", "$folder\licences" | Out-Null

Copy-Item "$release\crafter.exe", "$release\crafter-hook.exe", "$release\crafter-mcp.exe" $folder
Copy-Item "$release\crafter-cli.exe" "$folder\bin\crafter.exe"
Copy-Item "$root\NOTICE", "$root\packaging\portable\README.txt" $folder
Copy-Item "$root\packaging\licences\*" "$folder\licences"
Copy-Item "$root\LICENSE" "$folder\licences\Crafter.txt"
$size = (Get-ChildItem $folder -Recurse -File | Measure-Object Length -Sum).Sum / 1MB
if ($size -gt 35) { throw "The release folder has $size MB, more than 35 MB." }
New-Item -ItemType File "$folder\portable.flag" | Out-Null
$zip = "$package\Crafter-$version-portable.zip"
Compress-Archive $folder $zip

# Try it: unpack, start, close, and look where it wrote.
$try = "$package\try it"
Expand-Archive $zip $try
# Otherwise closing the window leaves it in the tray.
$config = New-Item -ItemType Directory "$try\Crafter\data\config" -Force
Set-Content "$config\settings.toml" "[ui]`nkeep_running = false"
$program = Start-Process "$try\Crafter\crafter.exe" -PassThru
try {
    for ($i = 0; $i -lt 100 -and $program.MainWindowTitle -ne 'Crafter'; $i++) {
        Start-Sleep -Milliseconds 100
        $program.Refresh()
    }
    [void]$program.CloseMainWindow()
    if (-not $program.WaitForExit(10000)) { throw 'The portable version did not start and close.' }
} finally { if (-not $program.HasExited) { $program.Kill() } }
if (-not (Select-String 'window_width' "$config\settings.toml" -Quiet)) { throw 'The portable version did not save its settings in its own folder.' }
Remove-Item $try -Recurse -Force
'{0}: folder {1:n1} MB, zip {2:n1} MB' -f $zip, $size, ((Get-Item $zip).Length / 1MB)

if ($Installer) {
    $places = "$env:LOCALAPPDATA\Programs", ${env:ProgramFiles(x86)}, $env:ProgramFiles
    $compiler = $places | ForEach-Object { "$_\Inno Setup 6\ISCC.exe" } | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $compiler) { throw 'Inno Setup 6 is missing: https://jrsoftware.org/isdl.php' }
    & $compiler /Qp "/DVersion=$version" "/DSource=$folder" "/DOutput=$package" "$root\packaging\installer\crafter.iss"
    if ($LASTEXITCODE -ne 0) { throw 'The installer was not built.' }
    '{0}: {1:n1} MB' -f "$package\Crafter-$version-setup.exe", ((Get-Item "$package\Crafter-$version-setup.exe").Length / 1MB)
}
