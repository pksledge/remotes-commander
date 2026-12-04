# Builds the setup and puts everything for a release into one folder and a ZIP:
#   dist\Remotes-Commander-<version>\  and  dist\Remotes-Commander-<version>.zip
# Start:  powershell -ExecutionPolicy Bypass -File make-release.ps1
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

# Full path: cmd can't use a network share as its current folder (the script
# switches there itself with pushd).
& cmd.exe /c "`"$PSScriptRoot\make-installer.cmd`""
if ($LASTEXITCODE -ne 0) { throw 'Setup konnte nicht gebaut werden.' }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
$name = "Remotes-Commander-$version"
$out = Join-Path 'dist' $name

function Copy-Tree($from, $to) {
    # Copies a folder, leaving out build output and Mac/Xcode leftovers.
    Get-ChildItem -LiteralPath $from -Recurse -File -Force |
        Where-Object { $_.FullName -notmatch '\\(target|\.swiftpm|\.build)\\|\.xctestproducts\\' -and $_.Name -ne '.DS_Store' } |
        ForEach-Object {
            $rel = $_.FullName.Substring((Resolve-Path -LiteralPath $from).ProviderPath.Length).TrimStart('\')
            $dest = Join-Path $to $rel
            New-Item -ItemType Directory -Force -Path (Split-Path $dest) | Out-Null
            Copy-Item -LiteralPath $_.FullName -Destination $dest -Force
            # Not hidden, so the ZIP includes it (e.g. .env.example).
            (Get-Item -LiteralPath $dest -Force).Attributes = 'Archive'
        }
}

New-Item -ItemType Directory -Force -Path $out | Out-Null
Copy-Item 'dist\Remotes-Commander-Setup.exe' (Join-Path $out "Remotes-Commander-Setup-$version.exe") -Force
Copy-Item 'README.txt' (Join-Path $out 'LIESMICH.txt') -Force

$doc = Join-Path $out 'Dokumentation'
New-Item -ItemType Directory -Force -Path $doc | Out-Null
Copy-Item 'docs\ONEDRIVE-DATEIFORMAT.md', 'EXPORT-FORMAT.md', 'ios\TESTFLIGHT.md' $doc -Force
# The step-by-step guide sits right next to the setup.
Copy-Item 'docs\ANLEITUNG-SCHRITT-FUER-SCHRITT.md' (Join-Path $out 'ANLEITUNG-SCHRITT-FUER-SCHRITT.md') -Force
Copy-Tree 'docs\testvector' (Join-Path $doc 'testvector')

Copy-Tree 'server' (Join-Path $out 'Sync-Server')
Copy-Tree 'ios' (Join-Path $out 'iPhone-iPad')

$zip = Join-Path 'dist' "$name.zip"
# .NET's ZIP keeps every file (Compress-Archive leaves out ones like .env.example).
Add-Type -AssemblyName System.IO.Compression.FileSystem
$zipFull = Join-Path (Resolve-Path 'dist').ProviderPath "$name.zip"
$tmp = "$zipFull.tmp"
if (Test-Path -LiteralPath $tmp) { [IO.File]::Delete($tmp) }
[IO.Compression.ZipFile]::CreateFromDirectory((Resolve-Path -LiteralPath $out).ProviderPath, $tmp, 'Optimal', $true)
Move-Item -LiteralPath $tmp -Destination $zipFull -Force
Write-Host "Fertig: $out"
Write-Host "        $zip"

# No copy into OneDrive: data and setup travel through the sync server or a shared
# (Syncthing) folder, as the person decided.
