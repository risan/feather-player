# Builds the program of a release. A plain `cargo build --release` would put the names of this PC's
# folders into it, and so the name of the user.
$ErrorActionPreference = 'Stop'

$cargo = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$flags = "target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=$cargo\registry\src=crates']"

Push-Location (Split-Path $PSScriptRoot)

try {
    # Does nothing when the libraries are those of this version.
    & "$PSScriptRoot\build-ffmpeg.ps1"

    # Cargo reports its progress as errors, which end a script when its output goes to a file.
    $ErrorActionPreference = 'Continue'
    cargo build --release --locked --config $flags

    if ($LASTEXITCODE -ne 0) {
        throw 'The build failed.'
    }
}
finally {
    Pop-Location
}
