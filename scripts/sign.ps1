# Signs the release build and writes its checksum, ready to attach to a release. Needs rsign
# (cargo install rsign2 --locked). The secret key stays outside of the repository.
param(
    [Parameter(Mandatory)] [string] $Key,
    [string] $Exe = 'target/release/feather-player.exe'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$path = (Resolve-Path (Join-Path $root $Exe)).Path
$version = [regex]::Match((Get-Content "$root/Cargo.toml" -Raw), '(?m)^version = "(\d+\.\d+\.\d+)"').Groups[1].Value
$public = [regex]::Match((Get-Content "$root/src/update.rs" -Raw), 'PUBLIC_KEY: &str = "([^"]+)"').Groups[1].Value
$signature = "$path.minisig"

if (-not $version -or -not $public) { throw 'Could not read the version or the public key.' }

$text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($path))

# A static import shows up as the plain DLL name. Users may not have this one.
if ($text -match '(?i)vcruntime\d+(_\d+)?\.dll') { throw 'This build needs the Visual C++ runtime.' }

# A build of the feature test-update does not have the second text, whatever key and version it has.
if (-not $text.Contains($public)) { throw 'This build does not have the public key of src/update.rs.' }
if ($text -notmatch "feather-player/$([regex]::Escape($version))(?!\d)") { throw "This is not a release build of version $version." }

rsign sign -W -s $Key -x $signature -c 'Feather Player release' -t "feather-player $version" $path | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Signing failed.' }

# Installed copies do this same check, with the key that they were built with.
rsign verify -P $public -x $signature $path
if ($LASTEXITCODE -ne 0) {
    Remove-Item $signature
    throw 'This key does not match the public key in src/update.rs.'
}

$hash = (Get-FileHash $path -Algorithm SHA256).Hash.ToLower()
Set-Content (Join-Path (Split-Path $path) 'SHA256SUMS.txt') "$hash  feather-player.exe`n" -NoNewline
"Signed $version, SHA-256 $hash"
