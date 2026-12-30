# Checks what a film can have besides its picture and sound, in the release window: picture subtitles,
# chapters, sound that is moved, and pictures that are saved. Works like drive.ps1, in half a minute.
# With -Shots <folder>, pictures of the window are written there.
param([string] $Shots = '')
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$feather = Join-Path $root 'target\release\feather-player.exe'
$film = Join-Path $root 'media\pictures.mkv'
# Feather remembers things and saves pictures in a folder of this script's own.
$data = Join-Path $root 'target\film-data'
. (Join-Path $PSScriptRoot 'window.ps1')

function Place-Text { $w.Drawn(7) }
function Saved { @(Get-ChildItem (Join-Path $data 'Pictures') -File -ErrorAction SilentlyContinue | Sort-Object LastWriteTime) }
# The middle of the subtitle, in the window's own picture.
function Middle-Colour {
    $box = Drawn-Box 0
    Colours @(, @(($box.x + $box.width / 2), ($box.y + $box.height / 2)))
}

With-Feather 'Chapters' "`"$film`"" {
    Check 'the film plays' (Wait-For { Plays 'pictures.mkv' } 8)
    Step-Aside $w
    Shift-Key N
    Check 'Shift N goes to the next chapter and names it' (Wait-For { (Label-Text) -eq '00:10  Chapter 2' -and (Seen-Between 9.9 12) }) "$(Label-Text) $(Seen)"
    Shift-Key N
    Check 'and to the one after' (Wait-For { (Label-Text) -eq '00:20  Bridge & lake' -and (Seen-Between 19.9 22) }) "$(Label-Text) $(Seen)"
    Shift-Key P
    Check 'Shift P goes back to the one before' (Wait-For { (Label-Text) -eq '00:10  Chapter 2' -and (Seen-Between 9.9 12) }) "$(Label-Text) $(Seen)"

    $middle = Center
    Right-Click $middle.x $middle.y
    # Open, Copied link, Play, Previous, Next, Speed, Repeat, Chapters.
    Menu-Keys Down, Down, Down, Down, Down, Down, Down, Down, Right, Down, Down, Return
    Check 'the right click menu has the chapters' (Wait-For { (Label-Text) -eq '00:20  Bridge & lake' -and (Seen-Between 19.9 22) }) "$(Label-Text) $(Seen)"

    Write-Host 'Picture subtitles'
    Hide-Controls
    Key S
    Check 'S takes those of a Blu-ray' (Wait-For { (Label-Text) -eq 'Subtitles: English PGS' }) (Label-Text)
    Check 'and they show' (Wait-For { (Subtitle) -eq '(picture)' } 4) (Subtitle)
    $box = Drawn-Box 0
    $picture = Drawn-Box 1
    $client = $w.Client()
    $wide = $picture.width * 600 / 1920
    $off = [math]::Abs(($box.x + $box.width / 2) - ($picture.x + $picture.width / 2))
    Check 'at their size, in the middle and in the window' ([math]::Abs($box.width - $wide) -le 2 -and $off -le 2 -and $box.y + $box.height -le $client.bottom) "$box on $picture"
    Key Space
    $colour = Middle-Colour
    Check 'in their colour' ($colour.R -gt 225 -and $colour.G -gt 225 -and $colour.B -gt 225) "$colour"
    Show-Controls
    $bar = Get-Part Seek
    Check 'above the controls while these show' (Wait-For { (Drawn-Box 0).y + (Drawn-Box 0).height -le $bar.y }) "$(Drawn-Box 0), $bar"
    Move-Mouse ([int]($bar.x + $bar.width * 0.6)) ([int]($bar.y + $bar.height / 2))
    # The line of the bar leaves some room at both ends. A gap is two pixels wide, so this takes the
    # darkest of a few in a row.
    $line = @{ x = $bar.x + (Px 14); width = $bar.width - 2 * (Px 14) }
    $marks = foreach ($part in 0.2, 0.25, 0.45, 0.5) {
        $row = -3..3 | ForEach-Object { , @(($line.x + $line.width * $part + $_), ($bar.y + $bar.height / 2)) }
        (Colours $row | ForEach-Object { $_.R + $_.G + $_.B } | Measure-Object -Minimum).Minimum
    }
    Check 'the bar has a gap where a chapter starts' ($marks[1] * 2 -lt $marks[0] -and $marks[3] * 2 -lt $marks[2]) "$marks"
    Check 'the seek bar says which chapter is under the mouse' (Wait-For { (Place-Text) -match '^00:2\d  Bridge & lake$' }) (Place-Text)
    Shot 'film-picture-subtitle'
    foreach ($kind in 'DVD', 'DVB') {
        Key S
        Check "those of a $kind show too, while it is paused" (Wait-For { (Label-Text) -eq "Subtitles: English $kind" -and (Subtitle) -eq '(picture)' }) "$(Label-Text) $(Subtitle)"
        $colour = Middle-Colour
        Check 'in their colour' ($colour.R -gt 225 -and $colour.G -gt 225 -and $colour.B -gt 225) "$colour"
    }

    Write-Host 'A saved picture'
    Control-Key S
    Check 'Ctrl S says where it is' (Wait-For { (Label-Text) -eq 'Saved in Pictures\Feather Player' } 8) (Label-Text)
    Shot 'film-saved'
    $file = (Saved)[0]
    Check 'it is named by the film and the time' ($file.Name -match '^pictures 0-00-2\d\.png$') $file.Name
    $image = [System.Drawing.Bitmap]::new($file.FullName)
    # The subtitle is a white box, and nothing else in the film is that bright.
    $brightest = 0
    for ($x = 0; $x -lt $image.Width; $x += 40) {
        for ($y = 0; $y -lt $image.Height; $y += 10) {
            $pixel = $image.GetPixel($x, $y)
            $brightest = [math]::Max($brightest, [math]::Min($pixel.R, [math]::Min($pixel.G, $pixel.B)))
        }
    }
    $corner = $image.GetPixel(2, 2)
    Check 'it has the size of the film' ($image.Width -eq 1920 -and $image.Height -eq 800) "$($image.Width)x$($image.Height)"
    Check 'and no subtitle, but the film' ($brightest -lt 200 -and $corner.R + $corner.G + $corner.B -gt 60) "$brightest $corner"
    $image.Dispose()
    $first = (Get-FileHash $file.FullName).Hash
    Control-Key S
    Check 'another one does not take its place' ((Wait-For { (Saved | Where-Object Extension -eq '.png').Count -eq 2 }) -and (Get-FileHash $file.FullName).Hash -eq $first) "$(Saved)"
    Check 'and nothing else is left there' (Wait-For { (Saved).Count -eq 2 }) "$(Saved)"

    Write-Host 'Sound that is moved'
    Shift-Key H
    Check 'Shift H plays it later' (Wait-For { (Label-Text) -eq 'Sound +0.05 s' }) (Label-Text)
    Shift-Key G
    Shift-Key G
    Check 'and Shift G earlier' (Wait-For { (Label-Text) -eq 'Sound -0.05 s' }) (Label-Text)
    Key Space
    Check 'the film goes on' (Wait-For { Running })
    # What a driver that was reset makes the window do.
    $w.Post(0x8000, 0, 0)
    # The film is opened again, which stops it for a moment.
    $stopped = Wait-For { -not (Running) }
    Check 'the film comes back after a reset of the graphics driver' ($stopped -and (Wait-For { (Kind) -eq 'video' -and (Running) } 8)) "stopped: $stopped"
    Shift-Key G
    Check 'and keeps it' (Wait-For { (Label-Text) -eq 'Sound -0.10 s' }) (Label-Text)
    Right-Click $middle.x $middle.y
    # The reset is the last item of the Sound submenu, which comes after Chapters.
    Menu-Keys Down, Down, Down, Down, Down, Down, Down, Down, Down, Right, Up, Return
    Check 'the menu takes it back' (Wait-For { (Label-Text) -eq 'Sound +0.00 s' }) (Label-Text)
    Close-Feather
}

Sum-Up
