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

# The prefix lets it reach names of more than 260 characters, which a checkout deep in other folders has.
function Remove-Build {
    if (Test-Path $build) {
        Remove-Item -LiteralPath "\\?\$build" -Recurse -Force
    }
}

Remove-Build

$vcpkg = Join-Path $build 'vcpkg'
New-Item -ItemType Directory $vcpkg, "$build\settings" | Out-Null

# vcpkg checks everything that it downloads against the checksums in this archive and in our port.
Get-Checked 'https://github.com/microsoft/vcpkg/archive/2d936b0c73f29bed136514e801335c74c2779203.tar.gz' "$build\vcpkg.tar.gz" `
    '28a8cfce55cd8c211de3c0a6b2adfd098d04d621c10d198201200656955a84c1'
& "$env:SystemRoot\System32\tar.exe" -xzf "$build\vcpkg.tar.gz" -C $vcpkg --strip-components 1

if ($LASTEXITCODE -ne 0) {
    throw 'The archive of vcpkg cannot be unpacked'
}

Get-Checked 'https://github.com/microsoft/vcpkg-tool/releases/download/2026-11-30/vcpkg.exe' "$vcpkg\vcpkg.exe" `
    '7c4019759e715731e068fe689b91e3c95c0dd2d3e64da80300c0e90cc3ca565b'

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
        # Nothing as a value removes it.
        Set-Item "Env:$name" $own[$name]
    }

    & "$vcpkg\vcpkg.exe" install ffmpeg --triplet $triplet --host-triplet $triplet --binarysource=clear `
        "--overlay-ports=$thirdParty\ports" "--overlay-triplets=$thirdParty\triplets"
}
finally {
    foreach ($name in $own.Keys) {
        Set-Item "Env:$name" $before[$name]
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
Remove-Build
Write-Host "FFmpeg is in $target"
