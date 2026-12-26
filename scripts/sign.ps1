# Signs the release build and collects the files of a release in target/release-files. Needs rsign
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

# The name of whoever built it is nobody's business.
if ($text -match '(?i)[a-z]:[\\/]Users[\\/]') { throw 'This build names a folder of a user. Build it with scripts/build-release.ps1.' }

rsign sign -W -s $Key -x $signature -c 'Feather Player release' -t "feather-player $version" $path | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'Signing failed.' }

# Installed copies do this same check, with the key that they were built with.
rsign verify -P $public -x $signature $path
if ($LASTEXITCODE -ne 0) {
    Remove-Item $signature
    throw 'This key does not match the public key in src/update.rs.'
}

# The license of FFmpeg asks for its source code beside every copy of the program.
$port = Get-Content "$root/third_party/ports/ffmpeg/portfile.cmake" -Raw
$commit = [regex]::Match($port, 'REF ([0-9a-f]{40})').Groups[1].Value
$expected = [regex]::Match($port, 'SHA512 ([0-9a-f]{128})').Groups[1].Value
$files = Join-Path $root 'target/release-files'
New-Item -ItemType Directory -Force $files | Out-Null
$source = Join-Path $files 'ffmpeg-source.tar.gz'

if (-not (Test-Path $source) -or (Get-FileHash $source -Algorithm SHA512).Hash -ne $expected) {
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest "https://github.com/FFmpeg/FFmpeg/archive/$commit.tar.gz" -OutFile $source -UseBasicParsing
    if ((Get-FileHash $source -Algorithm SHA512).Hash -ne $expected) { throw 'The FFmpeg source is not the one that was built.' }
}

Copy-Item $path, $signature, (Join-Path $root 'THIRD-PARTY.txt') $files -Force
$hash = (Get-FileHash $path -Algorithm SHA256).Hash.ToLower()
Set-Content (Join-Path $files 'SHA256SUMS.txt') "$hash  feather-player.exe`n" -NoNewline
"Signed $version, SHA-256 $hash. The files of the release are in $files"
