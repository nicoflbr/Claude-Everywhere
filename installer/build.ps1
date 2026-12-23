# Builds the release exe, the Windows installer and the portable zip, and collects them with
# SHA256SUMS.txt in target\dist\v<version>\ (the files attached to a GitHub release).
# Needs Inno Setup 6: winget install JRSoftware.InnoSetup
# No 'Stop' here: Windows PowerShell treats cargo's progress output on stderr as an error.
# Failures are caught through $LASTEXITCODE.
$root = Split-Path $PSScriptRoot -Parent
$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found: winget install JRSoftware.InnoSetup' }
Push-Location $root
try {
    # A running copy from target\release would lock the file.
    if (Test-Path "$root\target\release\claude-everywhere.exe") { Start-Process "$root\target\release\claude-everywhere.exe" --quit -Wait }
    # Keeps the user name of the build machine out of the exe.
    $env:RUSTFLAGS = "--remap-path-prefix=$env:USERPROFILE=~"
    cargo build --release
    if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
    & $iscc "/DAppVersion=$version" "$PSScriptRoot\claude-everywhere.iss"
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }

    $dist = "$root\target\dist\v$version"
    New-Item -ItemType Directory -Force $dist | Out-Null
    $setup = "claude-everywhere-$version-setup.exe"
    $zip = "claude-everywhere-$version-windows-x64.zip"
    Copy-Item "$root\target\installer\$setup" "$dist\$setup" -Force
    if (Test-Path "$dist\$zip") { Remove-Item "$dist\$zip" }
    Compress-Archive -Path "$root\target\release\claude-everywhere.exe", "$root\README.md", "$root\LICENSE", "$root\THIRD_PARTY_LICENSES.txt" -DestinationPath "$dist\$zip"
    $sums = foreach ($f in $setup, $zip) { "{0}  {1}" -f (Get-FileHash "$dist\$f" -Algorithm SHA256).Hash.ToLower(), $f }
    [IO.File]::WriteAllLines("$dist\SHA256SUMS.txt", $sums)
    Write-Host "Release files in $dist"
} finally { Pop-Location }
