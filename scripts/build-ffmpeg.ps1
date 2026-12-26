# Builds the FFmpeg that Feather is linked with into third_party/ffmpeg-static, and does nothing when
# it is already there. Needs the C++ Build Tools of Visual Studio 2022 and about 1 GB of free space.
# Everything else is downloaded in fixed versions, checked, and kept under third_party.
# third_party/README.md tells how to change FFmpeg and link Feather again.
# VCPKG_MAX_CONCURRENCY limits the number of compilers that run at once.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$thirdParty = Join-Path (Split-Path $PSScriptRoot) 'third_party'
$target = Join-Path $thirdParty 'ffmpeg-static'
$build = Join-Path $thirdParty 'build'
$triplet = 'x64-windows-feather'

# The libraries belong to exactly these files. Another version of them needs another build.
$recipe = @($PSCommandPath) + @(Get-ChildItem "$thirdParty\ports", "$thirdParty\triplets" -Recurse -File |
        Sort-Object FullName | ForEach-Object FullName)
$stamp = ($recipe | ForEach-Object { (Get-FileHash $_ -Algorithm SHA256).Hash }) -join "`n"
$stampFile = Join-Path $target 'recipe.sha256'

if ((Test-Path $stampFile) -and ((Get-Content $stampFile) -join "`n") -eq $stamp) {
    Write-Host "Already there: $target"
    exit 0
}

function Get-Checked([string] $address, [string] $file, [string] $hash) {
    Invoke-WebRequest $address -OutFile $file -UseBasicParsing

    if ((Get-FileHash $file -Algorithm SHA256).Hash -ne $hash) {
        throw "Checksum mismatch for $address"
    }
}

if (Test-Path $build) {
    Remove-Item $build -Recurse -Force
}

$vcpkg = Join-Path $build 'vcpkg'
New-Item -ItemType Directory $vcpkg, "$build\settings" | Out-Null

# vcpkg checks everything that it downloads against the checksums in this archive and in our port.
Get-Checked 'https://github.com/microsoft/vcpkg/archive/refs/tags/2026.10.16.tar.gz' "$build\vcpkg.tar.gz" `
    'c905d9c28dc6792c446647081bda071780aefce91cbdebf8eccd619f7fde8541'
& "$env:SystemRoot\System32\tar.exe" -xzf "$build\vcpkg.tar.gz" -C $vcpkg --strip-components 1

if ($LASTEXITCODE -ne 0) {
    throw 'The archive of vcpkg cannot be unpacked'
}

Get-Checked 'https://github.com/microsoft/vcpkg-tool/releases/download/2026-09-26/vcpkg.exe' "$vcpkg\vcpkg.exe" `
    '2a4ae1467b9e797964c60c919d057b9e5dc1ec03f4b9632c1150026db25201f2'

# vcpkg would keep its settings in the user's profile, and use the vcpkg of that user.
$own = @{
    LOCALAPPDATA = "$build\settings"; VCPKG_ROOT = $vcpkg; VCPKG_DISABLE_METRICS = '1'
    VCPKG_DOWNLOADS = $null; VCPKG_DEFAULT_TRIPLET = $null
}
$before = @{}

foreach ($name in $own.Keys) {
    $before[$name] = [Environment]::GetEnvironmentVariable($name)
}

try {
    foreach ($name in $own.Keys) {
        [Environment]::SetEnvironmentVariable($name, $own[$name])
    }

    & "$vcpkg\vcpkg.exe" install ffmpeg --triplet $triplet --host-triplet $triplet --binarysource=clear `
        "--overlay-ports=$thirdParty\ports" "--overlay-triplets=$thirdParty\triplets"
}
finally {
    foreach ($name in $own.Keys) {
        [Environment]::SetEnvironmentVariable($name, $before[$name])
    }
}

if ($LASTEXITCODE -ne 0) {
    throw "The build failed. Its logs are in $vcpkg\buildtrees"
}

if (Test-Path $target) {
    Remove-Item $target -Recurse -Force
}

$installed = Join-Path $vcpkg "installed\$triplet"
New-Item -ItemType Directory "$target\licenses" | Out-Null
Copy-Item "$installed\include", "$installed\lib" $target -Recurse

foreach ($library in 'ffmpeg', 'dav1d', 'zlib', 'bzip2', 'liblzma') {
    Copy-Item "$installed\share\$library\copyright" "$target\licenses\$library.txt"
}

Set-Content $stampFile $stamp -Encoding Ascii

# Half a gigabyte of sources, tools and objects that nothing needs any more.
Remove-Item $build -Recurse -Force
Write-Host "FFmpeg is in $target"
