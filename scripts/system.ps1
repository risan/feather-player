# Checks what other programs and Windows see of Feather: the media controls of Windows, what a screen
# reader reads, always on top, and what plays after the end. Takes less than a minute.
# Needs a release build and the files of scripts/make-media.sh. Nothing is typed into other programs, but
# Windows can give the window the focus when a screen reader presses something in it. The entry in "Open with" is left to the tests in src/openwith.rs,
# because here it would change the registry of the user.
param([string] $Shots = '')
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$feather = Join-Path $root 'target\release\feather-player.exe'
$trips = Join-Path $root 'media\drive\Trips'
$songs = Join-Path $root 'media\drive\Songs'
$data = Join-Path $root 'target\system-data'
. (Join-Path $PSScriptRoot 'window.ps1')

# ----- The media controls -----
Add-Type -AssemblyName System.Runtime.WindowsRuntime
$null = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager, Windows.Media.Control, ContentType = WindowsRuntime]
$media = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionManager]
$properties = [Windows.Media.Control.GlobalSystemMediaTransportControlsSessionMediaProperties, Windows.Media.Control, ContentType = WindowsRuntime]
$asTask = [System.WindowsRuntimeSystemExtensions].GetMethods() | Where-Object {
    $_.Name -eq 'AsTask' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IAsyncOperation`1'
} | Select-Object -First 1
function Await($operation, [type] $type) {
    $task = $asTask.MakeGenericMethod($type).Invoke($null, @($operation))
    if (-not $task.Wait(5000)) { throw 'Windows did not answer' }
    $task.Result
}
$manager = Await ($media::RequestAsync()) $media
# Feather as Windows shows it, by the name of its program. Other programs are left alone, and so is a
# Feather that the user has open: it could not be told apart from that of the test.
function Session { $manager.GetSessions() | Where-Object { $_.SourceAppUserModelId -like '*feather-player*' } | Select-Object -First 1 }
function Now-Shown { Await ((Session).TryGetMediaPropertiesAsync()) $properties }
# The colour in the middle of the cover, after Windows has read it.
function Cover-Colour {
    $type = [Windows.Storage.Streams.IRandomAccessStreamWithContentType, Windows.Storage.Streams, ContentType = WindowsRuntime]
    # PowerShell does not see that the stream of Windows fits, so the method is called by reflection.
    $open = [System.IO.WindowsRuntimeStreamExtensions].GetMethods() | Where-Object {
        $_.Name -eq 'AsStreamForRead' -and $_.GetParameters().Count -eq 1 -and $_.GetParameters()[0].ParameterType.Name -eq 'IInputStream'
    }
    $stream = $open.Invoke($null, @((Await ((Now-Shown).Thumbnail.OpenReadAsync()) $type)))
    $picture = [System.Drawing.Bitmap]::new($stream)
    $colour = $picture.GetPixel([int]($picture.Width / 2), [int]($picture.Height / 2))
    "$($picture.Width -eq $picture.Height) $($colour.R) $($colour.G) $($colour.B)"
}
function Status { "$((Session).GetPlaybackInfo().PlaybackStatus)" }

# ----- A screen reader -----
Add-Type -AssemblyName UIAutomationClient, UIAutomationTypes
Add-Type -ReferencedAssemblies UIAutomationClient, UIAutomationTypes, WindowsBase -TypeDefinition @"
using System.Collections.Generic;
using System.Windows.Automation;

// What Windows tells a screen reader about one process.
public static class Heard {
    static readonly List<string> names = new List<string>();
    static int process;
    static readonly AutomationFocusChangedEventHandler handler = (source, _) => {
        try {
            var now = ((AutomationElement)source).Current;
            if (now.ProcessId == process) { lock (names) names.Add(now.Name); }
        } catch (ElementNotAvailableException) { }
    };
    public static void Start(int id) { process = id; lock (names) names.Clear(); Automation.AddAutomationFocusChangedEventHandler(handler); }
    public static void Stop() { Automation.RemoveAutomationFocusChangedEventHandler(handler); }
    public static string Last() { lock (names) return names.Count == 0 ? "" : names[names.Count - 1]; }
}
"@
$walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
function Window-Element { [System.Windows.Automation.AutomationElement]::FromHandle($w.Window) }
function Within($element) {
    $child = $walker.GetFirstChild($element)
    while ($child) { $child; $child = $walker.GetNextSibling($child) }
}
function Element([string] $name) { Within (Window-Element) | Where-Object { $_.Current.Name -like $name } | Select-Object -First 1 }
function Kind-Of($element) { $element.Current.ControlType.ProgrammaticName -replace 'ControlType\.', '' }
function Pattern($element, [string] $name) { $element.GetCurrentPattern(("System.Windows.Automation.${name}Pattern" -as [type])::Pattern) }

if (Session) { throw 'Close the Feather that plays, and run this again' }
function Check-Gone { Check 'they are empty once the window is closed' (Wait-For { $null -eq (Session) }) }

With-Feather 'The media controls of Windows' "`"$songs\02 Quiet Harbour.flac`"" {
    Check 'they show the song' (Wait-For { $null -ne (Session) -and (Now-Shown).Title -ne '' })
    $now = Now-Shown
    Check 'with its title and artist' ($now.Title -eq 'Quiet Harbour' -and $now.Artist -eq 'The Paper Lanterns') "$($now.Title), $($now.Artist)"
    Check 'as music that plays' ("$($now.PlaybackType)" -eq 'Music' -and (Status) -eq 'Playing') "$($now.PlaybackType), $(Status)"
    Check 'their button pauses' ((Await ((Session).TryPauseAsync()) ([bool])) -and (Wait-For { Paused }))
    Check 'and they know it' (Wait-For { (Status) -eq 'Paused' }) (Status)
    Key Space
    Check 'they see that Space plays' (Wait-For { (Status) -eq 'Playing' }) (Status)
    Check 'their button goes to the next file' ((Await ((Session).TrySkipNextAsync()) ([bool])) -and (Wait-For { Title-Is '03 untitled recording.flac' })) ($w.Title())
    Check 'which they show by its name' (Wait-For { (Now-Shown).Title -eq '03 untitled recording.flac' }) (Now-Shown).Title
    Start-Sleep -Milliseconds 600
    # Windows can bring one press both ways: 0x8004 is that of the controls, with 1 for pause.
    $null = $w.Send(0x0319, 0, (14 -shl 16))
    $null = $w.Send(0x8004, 1, 0)
    Check 'a press that comes twice counts once' (Paused)
    $null = $w.Send(0x0319, 0, (14 -shl 16))
    Check 'and the next one counts again' (-not (Paused))
    Key PageDown
    Check 'a file that cannot be played is not shown' (Wait-For { $null -eq (Session) })
    $w.Drop(@("$trips\$('Hill walk 1.mkv')"))
    Check 'a video is shown as one' (Wait-For { $null -ne (Session) -and "$((Now-Shown).PlaybackType)" -eq 'Video' })
    Close-Feather
}
Check-Gone

With-Feather 'The cover' "`"$root\media\music.mp3`"" {
    $null = Wait-For { $null -ne (Session) -and $null -ne (Now-Shown).Thumbnail }
    $c = $w.Client()
    $drawn = $w.Picture()
    # The cover is 104 wide, at the left and in the middle of the room above the controls.
    $pixel = $drawn.GetPixel((Px (16 + 52)), [int](((Px 32) + $c.bottom - (Px 62)) / 2))
    $drawn.Dispose()
    $shown = Cover-Colour
    Check 'is the one that the window draws' ($shown -eq "True $($pixel.R) $($pixel.G) $($pixel.B)") "$shown, not $($pixel.R) $($pixel.G) $($pixel.B)"
}
Check-Gone

With-Feather 'A screen reader and a video' "`"$trips\Hill walk 1.mkv`"" {
    $null = Wait-For { (Kind) -eq 'video' }
    Key Space
    $elements = @(Within (Window-Element))
    $names = $elements | ForEach-Object { $_.Current.Name }
    Check 'it finds the file and the controls' (@('Hill walk 1.mkv', 'Position', 'Play', 'Next file', 'Volume', 'Full screen', 'Close' | Where-Object { $_ -notin $names }).Count -eq 0) ($names -join ', ')
    Check 'each element has a name' (@($names | Where-Object { -not $_ }).Count -eq 0)
    $play = Get-Part Play
    $corner = $w.ToScreen($play.x, $play.y)
    $place = (Element 'Play').Current.BoundingRectangle
    Check 'in the place where it is drawn' ([math]::Abs($place.X - $corner.x) -le 1 -and [math]::Abs($place.Y - $corner.y) -le 1 -and [math]::Abs($place.Width - $play.width) -le 1) "$place"
    $under = [System.Windows.Automation.AutomationElement]::FromPoint([System.Windows.Point]::new($place.X + 5, $place.Y + 5))
    # Another window can lie over this one.
    if ($under.Current.ProcessId -eq $w.Id) { Check 'and under the mouse' ($under.Current.Name -eq 'Play') $under.Current.Name }
    Check 'a control that can do nothing says so' (-not (Element 'Previous file').Current.IsEnabled)

    (Pattern (Element 'Play') Invoke).Invoke()
    Check 'it presses a button' (Wait-For { -not (Paused) })
    Check 'whose name changes' (Wait-For { $null -ne (Element 'Pause') })
    (Pattern (Element 'Pause') Invoke).Invoke()
    $null = Wait-For { Paused }
    (Pattern (Element 'Position') RangeValue).SetValue(60)
    Check 'it moves the position' (Wait-For { Seen-Between 59.9 60.1 }) (Seen)
    Check 'and reads it' ((Pattern (Element 'Position') Value).Current.Value -eq '01:00 of 02:00') (Pattern (Element 'Position') Value).Current.Value
    (Pattern (Element 'Volume') RangeValue).SetValue(40)
    Check 'it sets the volume' (Wait-For { (Volume) -eq 40 }) (Volume)

    [Heard]::Start($w.Id)
    try {
        # Setting the volume gave it the focus.
        Key Tab
        Check 'it hears where Tab goes' (Wait-For { [Heard]::Last() -eq 'Time 01:00 / 02:00' }) ([Heard]::Last())
        Key T
        Check 'and into an open menu' (Wait-For { [Heard]::Last() -eq 'Off' }) ([Heard]::Last())
        $menu = @(Within (Window-Element) | Where-Object { (Kind-Of $_) -eq 'Menu' })[0]
        $off = @(Within $menu | Where-Object { $_.Current.Name -eq 'Off' })[0]
        Check 'whose choice that is on is selected' ((Pattern $off SelectionItem).Current.IsSelected)
        Key Down
        Check 'and on through its rows' (Wait-For { [Heard]::Last() -like 'Open a file*' }) ([Heard]::Last())
        Key Escape
        Key Escape
    }
    finally {
        [Heard]::Stop()
    }

    Click-Part Speed
    $menu = @(Within (Window-Element) | Where-Object { (Kind-Of $_) -eq 'Menu' })[0]
    $chosen = @((Pattern $menu Selection).Current.GetSelection())
    Check 'a menu knows its choice that is on' ($chosen.Count -eq 1 -and $chosen[0].Current.Name -eq ('1' + [char] 0xd7)) $chosen.Count
    $slow = @(Within $menu)[1]
    Key T
    $null = Wait-For { (Menu-Text) -match 'Subtitles' }
    $refused = try { (Pattern $slow Invoke).Invoke(); $false } catch { $true }
    Check 'a row of a menu that is gone cannot be pressed' ($refused -and (MenuOpen) -and (Speed) -eq 100) "$refused, $(Speed)"
    $command = @(Within @(Within (Window-Element) | Where-Object { (Kind-Of $_) -eq 'Menu' })[0] | Where-Object { $_.Current.Name -like 'Open a file*' })[0]
    Check 'one that only does something is no choice' (@($command.GetSupportedPatterns() | Where-Object { $_.ProgrammaticName -like 'SelectionItem*' }).Count -eq 0)
    Key Escape

    Key F1
    Check 'it reads what the keys do' (Wait-For { $null -ne (Element '*F1: These keys*') })
    Key Escape
}

With-Feather 'A screen reader and the list' "`"$songs\01 Rainy Terrace.flac`"" {
    $null = Wait-For { (Kind) -eq 'music' -and (Count) -eq 4 }
    # The song is short, and the next one would come by itself.
    Key Space
    Start-Sleep -Seconds 2
    $before = $w.PrivateMegabytes()
    (Pattern (Element 'Files in this folder') Toggle).Toggle()
    Check 'it opens the list' (Wait-For { ListOpen })
    $list = @(Within (Window-Element) | Where-Object { (Kind-Of $_) -eq 'List' })[0]
    $rows = @(Within $list)
    Check 'which has the files' ($rows.Count -eq 4 -and $rows[1].Current.Name -eq '02 Quiet Harbour.flac') $rows.Count
    Check 'the one that plays is selected' ((Pattern $rows[0] SelectionItem).Current.IsSelected -and -not (Pattern $rows[1] SelectionItem).Current.IsSelected)
    (Pattern $rows[0] SelectionItem).Select()
    Check 'selecting it again leaves it alone' (Paused)
    $list.SetFocus()
    Key Down
    Check 'the arrows move from the row that plays' (Wait-For { $w.HasFocus() -and [System.Windows.Automation.AutomationElement]::FocusedElement.Current.Name -eq '02 Quiet Harbour.flac' })
    (Pattern $rows[1] Invoke).Invoke()
    Check 'it plays another' (Wait-For { Title-Is '02 Quiet Harbour.flac' }) ($w.Title())
    Check 'and reads its title and artist' (Wait-For { $null -ne (Element 'Quiet Harbour, The Paper Lanterns, *') })
    Write-Host ('  before {0:N1} MB, with a screen reader {1:N1} MB' -f $before, $w.PrivateMegabytes())
}

With-Feather 'Always on top' "`"$trips\Hill walk 1.mkv`"" {
    $null = Wait-For { (Kind) -eq 'video' }
    Check 'a window is not on top by itself' (-not (OnTop))
    # Windows takes it only from a window that is in front.
    (Element 'Pause').SetFocus()
    $front = Wait-For { $w.HasFocus() }
    Control-Key T
    Check 'Ctrl+T keeps it on top' ($front -and (OnTop) -and (Wait-For { (Label-Text) -eq 'Always on top' })) "in front: $front, $(Label-Text)"
    Shot 'on-top'
    Key F
    Key F
    Check 'also after full screen' (OnTop)
    Control-Key T
    Check 'and lets it go' (-not (OnTop))
}

With-Feather 'After the end' "`"$songs\03 untitled recording.flac`"" {
    $null = Wait-For { (Kind) -eq 'music' -and (Count) -eq 4 }
    Check 'nothing repeats by itself' ((Repeat) -eq 'off') (Repeat)
    Key R
    Check 'R repeats the file' ((Repeat) -eq 'file' -and (Wait-For { (Label-Text) -eq 'Repeat this file' })) (Label-Text)
    Shot 'repeat'
    Key End
    $null = Wait-For { (Position) -gt 1 }
    Check 'which plays again after its end' (Wait-For { (Position) -lt 1 -and -not (Ended) } 9) (Position)
    Check 'and is still the same' (Title-Is '03 untitled recording.flac') ($w.Title())
    Key R
    Check 'R again repeats the folder' ((Repeat) -eq 'folder') (Repeat)
    # The last file cannot be played, so the folder of the videos shows how it goes round.
    $w.Drop(@("$trips\Market day by the old harbour, a long walk in the rain.webm"))
    $null = Wait-For { (Kind) -eq 'video' -and (Count) -eq 4 }
    Key End
    Check 'after its last video comes the first' (Wait-For { Title-Is 'Hill walk 1.mkv' } 9) ($w.Title())
    Key R
    Check 'and then it is off' ((Repeat) -eq 'off') (Repeat)
}

$pipe = "feather-system-$PID.flac"
[PipeFile]::Serve($pipe, "$songs\01 Rainy Terrace.flac")
With-Feather 'A file that cannot jump' "\\.\pipe\$pipe" {
    $null = Wait-For { (Kind) -eq 'music' -and (Position) -gt 0 }
    Key R
    $null = Wait-For { (Position) -gt 2 }
    Check 'starts again too' (Wait-For { (Position) -lt 1 } 6) (Position)
    Check 'and plays' (Wait-For { (Position) -gt 1 -and (Position) -lt 3 }) (Position)
}

Sum-Up
