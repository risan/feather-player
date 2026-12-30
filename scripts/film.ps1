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
    # Where the subtitle would be, and a corner.
    $low = $image.GetPixel(960, 790)
    $corner = $image.GetPixel(2, 2)
    Check 'it has the size of the film' ($image.Width -eq 1920 -and $image.Height -eq 800) "$($image.Width)x$($image.Height)"
    Check 'and no subtitle, but the film' ($low.R -lt 150 -and $corner.R + $corner.G + $corner.B -gt 60) "$low $corner"
    $image.Dispose()
    Control-Key S
    Check 'another one does not take its place' (Wait-For { (Saved).Count -eq 2 }) (Saved).Count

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
    $null = Wait-For { (Kind) -eq 'video' -and (Running) } 8
    Shift-Key G
    Check 'a reset of the graphics driver keeps it' (Wait-For { (Label-Text) -eq 'Sound -0.10 s' }) (Label-Text)
    Right-Click $middle.x $middle.y
    # The reset is the last item of the Sound submenu, which comes after Chapters.
    Menu-Keys Down, Down, Down, Down, Down, Down, Down, Down, Down, Right, Up, Return
    Check 'the menu takes it back' (Wait-For { (Label-Text) -eq 'Sound +0.00 s' }) (Label-Text)
    Close-Feather
}

Sum-Up
