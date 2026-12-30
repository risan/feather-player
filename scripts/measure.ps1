# Reports the start time and the private working set of Feather (AC3, AC4).
# Needs a release build and the files of scripts/make-media.sh. Windows appear without taking focus.
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$feather = Join-Path $root 'target\release\feather-player.exe'
$media = Join-Path $root 'media'
$harbour = "$media\drive\Songs\02 Quiet Harbour.flac"

# Feather remembers things in a folder of this script's own, never in the user's. It starts with as many
# files as Feather keeps, all made up, which the empty window lists. It is muted.
$data = Join-Path $root 'target\measure-data'
$Shots = ''
. (Join-Path $PSScriptRoot 'window.ps1')
Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $data | Out-Null
$remembered = @('feather 1', "volume`t1`t1") + @(1..50 | ForEach-Object {
        "file`t`t2538`t`t`tC:\made-up\A film with a name of a usual length $_.mkv"
    })
Set-Content -Path (Join-Path $data 'memory.txt') -Value $remembered -Encoding Ascii

function Measure-Start([string] $arguments) {
    # The first run warms the file cache, and is not counted.
    $times = foreach ($run in 0..10) {
        $w = [Feather]::new($feather, $arguments, '')
        Start-Sleep -Milliseconds 300
        $w.Dispose()
        if ($run -gt 0) { $w.StartMilliseconds }
    }
    $sorted = @($times | Sort-Object)
    'median {0,5:N0} ms   worst {1,5:N0} ms' -f (($sorted[4] + $sorted[5]) / 2), $sorted[-1]
}

# The highest of three samples, 4 seconds apart. $prepare brings the window to what is measured, and
# $test ends the script when it is not there, or not any more.
function Measure-Memory([string] $arguments, [scriptblock] $test = {}, [scriptblock] $prepare = {}, [string] $log = '') {
    $w = [Feather]::new($feather, $arguments, $log)
    try {
        . $prepare
        $samples = foreach ($sample in 1..3) {
            Start-Sleep -Seconds 4
            . $test
            $w.PrivateMegabytes()
        }
    }
    finally {
        $w.Dispose()
    }
    '{0,6:N1} MB' -f ($samples | Measure-Object -Maximum).Maximum
}

# Runs the actions with a folder of their own, which goes away after.
function With-Folder([scriptblock] $actions) {
    $folder = Join-Path $root 'target\measure-folder'
    Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $folder | Out-Null
    try {
        . $actions
    }
    finally {
        Remove-Item $folder -Recurse -Force
    }
}

# A silent song in a folder of 10,000 names.
function Measure-Folder {
    With-Folder {
        $song = Join-Path $folder '00000 silent.flac'
        Copy-Item $harbour $song
        foreach ($number in 1..9999) {
            [IO.File]::Create(('{0}\{1:D5} a made-up name of a usual length.mp3' -f $folder, $number)).Dispose()
        }
        Measure-Memory "`"$song`"" { if ((Count) -ne 10000) { throw "the folder has $(Count) files, not 10000" } }
    }
}

# A silent video, and then a silent song in the same window.
function Measure-VideoThenMusic {
    Measure-Memory "`"$media\drive\Trips\Hill walk 1.mkv`"" -prepare {
        Start-Sleep -Seconds 4
        if ((Kind) -ne 'video') { throw 'the video never played' }
        $w.Drop(@($harbour))
        # The graphics driver gives back what the video took within some seconds.
        Start-Sleep -Seconds 8
    } -test {
        if ((Kind) -ne 'music') { throw 'the song does not play' }
    }
}

# Plays music as a user does, with a full list of remembered files and the thread that writes it.
function Measure-Music([string] $file) {
    $before = 0
    Measure-Memory "`"$file`"" {
        if ((Kind) -ne 'music') { throw "$file does not play as music" }
        $position = Position
        if ($position -lt $before + 3) { throw "$file stopped playing" }
        $before = $position
    }
    $files = @(Get-Content (Join-Path $data 'memory.txt') -Encoding UTF8) -match '^file'
    if ($files.Count -ne 50 -or -not $files[0].EndsWith("`t$file")) {
        throw "$file was not remembered as the newest of 50 files"
    }
}

# A song whose name says video.
function Measure-Misnamed {
    With-Folder {
        $song = Join-Path $folder 'A song.mp4'
        Copy-Item "$media\music.flac" $song
        Measure-Music $song
    }
}

# Plays a video and measures only while it plays as named: with the streams, the decoder and the
# sound card that the player says it uses.
function Measure-Playing([string] $file, [string] $decoder) {
    $output = Join-Path $root 'target\measure.txt'
    $ready = "open video=true audio=true decoder=$decoder output=sound-card"
    $played = 0
    Measure-Memory "--self-test `"$media\$file`" --seconds 30" -log $output -prepare {
        if (-not (Wait-For { @(Get-Content $output) -match '^open ' } 25)) { throw "$file never played" }
        $open = @(@(Get-Content $output) -match '^open ')[0]
        if ($open -ne $ready) { throw "$file plays as '$open', not as '$ready'" }
    } -test {
        $lines = @(Get-Content $output)
        $now = @($lines -match '^playing ').Count
        if ($now -lt $played + 2 -or ($lines -match '^(summary|message) ')) { throw "$file stopped playing" }
        $played = $now
    }
}

# A 1080p film that stands on a picture subtitle, after a picture of it was saved.
function Measure-Film {
    Measure-Memory "`"$media\pictures.mkv`"" -prepare {
        if (-not (Wait-For { Plays 'pictures.mkv' } 8)) { throw 'the film never played' }
        # To the chapter of 20 s. A subtitle shows from 21 s to 25 s.
        Shift-Key N
        Shift-Key N
        Key S
        if (-not (Wait-For { (Subtitle) -eq '(picture)' })) { throw 'the subtitle does not show' }
        Key Space
        Control-Key S
        if (-not (Wait-For { (Label-Text) -match '^Saved in ' })) { throw 'the picture was not saved' }
    } -test {
        if ((Subtitle) -ne '(picture)') { throw 'the subtitle went away' }
    }
}

'Start to a visible window (warm, 10 runs)'
'  empty window      ' + (Measure-Start '')
'  with a video      ' + (Measure-Start "`"$media\h264_1080p.mkv`"")
'Private working set'
'  empty window      ' + (Measure-Memory '')
'  music, MP3        ' + (Measure-Music "$media\music.mp3")
'  music, FLAC       ' + (Measure-Music "$media\music.flac")
'  music, big cover  ' + (Measure-Music "$media\music_big_cover.mp3")
'  music named MP4   ' + (Measure-Misnamed)
'  music, 10,000 names  ' + (Measure-Folder)
'  music after a video  ' + (Measure-VideoThenMusic)
'  1080p H.264       ' + (Measure-Playing 'sync_1080p.mkv' 'graphics-card')
'  1080p, picture subtitle  ' + (Measure-Film)
'  4K HEVC 10-bit    ' + (Measure-Playing 'sync_4k10.mkv' 'graphics-card')
'  1080p, processor  ' + (Measure-Playing 'h264_10bit.mkv' 'processor')
Remove-Item $data -Recurse -Force
