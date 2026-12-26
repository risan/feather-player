# Downloads the FFmpeg that Feather is built with into third_party/ffmpeg.
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

$release = 'https://github.com/BtbN/FFmpeg-Builds/releases/download/latest'
$name = 'ffmpeg-n9.1-latest-win64-lgpl-shared-9.1'
$target = Join-Path $PSScriptRoot '..\third_party\ffmpeg'

if (Test-Path $target) {
    Write-Host "Already there: $target"
    exit 0
}

$work = Join-Path $env:TEMP ('feather-ffmpeg-' + [guid]::NewGuid())
New-Item -ItemType Directory $work | Out-Null

try {
    Invoke-WebRequest "$release/$name.zip" -OutFile "$work\$name.zip" -UseBasicParsing
    Invoke-WebRequest "$release/checksums.sha256" -OutFile "$work\checksums.sha256" -UseBasicParsing

    $line = Get-Content "$work\checksums.sha256" | Where-Object { $_ -match "\s\*?$([regex]::Escape("$name.zip"))$" }

    if (-not $line) {
        throw "checksums.sha256 has no line for $name.zip"
    }

    $expected = ($line -split '\s+')[0]
    $actual = (Get-FileHash "$work\$name.zip" -Algorithm SHA256).Hash

    if ($actual -ne $expected) {
        throw "Checksum mismatch for $name.zip"
    }

    Expand-Archive "$work\$name.zip" -DestinationPath $work
    New-Item -ItemType Directory (Split-Path $target) -Force | Out-Null
    Move-Item "$work\$name" $target
    Write-Host "FFmpeg is in $target"
}
finally {
    Remove-Item $work -Recurse -Force
}
