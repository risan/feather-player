# Drives an update from one build to the next (R4 to R7), with a server and a key of its own. The two
# builds have the feature test-update, which takes the address, the key and the version from the
# environment at build time. Nothing here can reach GitHub.
# Needs rsign (cargo install rsign2 --locked) and the files of scripts/make-media.sh. As with
# drive.ps1, keep the mouse away. With -Shots <folder>, pictures of the window are written there.
param([string] $Shots = '')
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$work = Join-Path $root 'target\update-test'
$data = Join-Path $work 'data'
$record = Join-Path $data 'update.txt'
# A name of the user's own, with a space and letters outside of ASCII.
$folder = Join-Path $work "F$([char]0xEB)ather $([char]0x4E16)"
$feather = Join-Path $folder "My pl$([char]0xE4)yer.exe"
$film = Join-Path $root 'media\drive\Trips\Hill walk 1.mkv'
$song = Join-Path $root 'media\drive\Songs\02 Quiet Harbour.flac'
. (Join-Path $PSScriptRoot 'window.ps1')

Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.IO;
using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Threading;

public static class Releases {
    static readonly List<string> asked = new List<string>();
    public static volatile byte[] Program, Signature;
    // Milliseconds for each hundredth of the program, and whether the server answers at all.
    public static volatile int Slowness;
    public static volatile bool Broken;
    static TcpListener listener;

    public static string[] Asked() { lock (asked) { return asked.ToArray(); } }

    public static void Serve(int port) {
        lock (asked) { asked.Clear(); }
        listener = new TcpListener(IPAddress.Loopback, port);
        listener.Start();
        var waiting = new Thread(() => {
            while (true) {
                TcpClient client;
                try { client = listener.AcceptTcpClient(); }
                catch (SocketException) { return; }
                catch (InvalidOperationException) { return; }
                var thread = new Thread(() => {
                    try { using (client) { Answer(client.GetStream()); } }
                    catch (IOException) { }
                });
                thread.IsBackground = true;
                thread.Start();
            }
        });
        waiting.IsBackground = true;
        waiting.Start();
    }

    public static void Stop() {
        listener.Stop();
        Program = Signature = null;
    }

    static void Answer(NetworkStream stream) {
        var reader = new StreamReader(stream);
        var path = reader.ReadLine().Split(' ')[1];
        while (!string.IsNullOrEmpty(reader.ReadLine())) { }
        lock (asked) { asked.Add(path); }
        if (Broken) { return; }
        var body = path == "/latest/download/feather-player.exe.minisig" ? Signature
            : path == "/download/v0.2.0/feather-player.exe" ? Program : null;
        var head = "HTTP/1.1 " + (body == null ? "404 Not Found" : "200 OK") + "\r\nContent-Length: "
            + (body == null ? 0 : body.Length) + "\r\nConnection: close\r\n\r\n";
        stream.Write(Encoding.ASCII.GetBytes(head), 0, head.Length);
        if (body == null) { return; }
        int part = body.Length / 100 + 1;
        for (int at = 0; at < body.Length; at += part) {
            stream.Write(body, at, Math.Min(part, body.Length - at));
            if (body == Program) { Thread.Sleep(Slowness); }
        }
        stream.Flush();
    }
}
"@

$port = 48731
[Releases]::Serve($port)
function Processes { @(Get-Process | Where-Object { $_.Path -eq $feather }) }
try {
    New-Item -ItemType Directory -Force $work | Out-Null
    $key = Join-Path $work 'test.key'
    if (-not (Test-Path $key)) {
        rsign generate -W -E -f -p "$work\test.pub" -s $key | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'no test key' }
    }

    # The program of this version, from the current source.
    function Build([string] $version) {
        $names = @{
            FEATHER_TEST_RELEASES = "http://127.0.0.1:$port"
            FEATHER_TEST_KEY = @(Get-Content "$work\test.pub")[-1]
            FEATHER_TEST_VERSION = $version
            # Whether an update works does not hang on these, and without them the builds take less time.
            CARGO_PROFILE_RELEASE_LTO = 'off'
            CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '16'
        }
        $before = @{}
        foreach ($name in $names.Keys) { $before[$name] = [Environment]::GetEnvironmentVariable($name) }
        # Cargo reports its progress as errors, which must not end this script.
        $ErrorActionPreference = 'Continue'
        try {
            foreach ($name in $names.Keys) { [Environment]::SetEnvironmentVariable($name, $names[$name]) }
            cargo build --release --locked --features test-update --target-dir "$root\target\update-build" 2>&1 |
                ForEach-Object { "$_" } | Out-File "$work\build.txt"
        }
        finally {
            foreach ($name in $names.Keys) { [Environment]::SetEnvironmentVariable($name, $before[$name]) }
        }
        if ($LASTEXITCODE -ne 0) { throw "the build failed, see $work\build.txt" }
        Copy-Item "$root\target\update-build\release\feather-player.exe" "$work\$version.exe" -Force -ErrorAction Stop
    }

    Write-Host 'Building 0.1.0 and 0.2.0'
    Build '0.1.0'
    Build '0.2.0'
    # The signature file of a program that is released as this version.
    function Sign([string] $program, [string] $version) {
        rsign sign -W -s $key -x "$work\test.sig" -c test -t "feather-player $version" $program | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'no signature' }
        return , [IO.File]::ReadAllBytes("$work\test.sig")
    }
    $good = [IO.File]::ReadAllBytes("$work\0.2.0.exe")
    $signature = Sign "$work\0.2.0.exe" '0.2.0'

    function Is-Version([string] $version) {
        (Get-FileHash $feather).Hash -eq (Get-FileHash "$work\$version.exe").Hash
    }
    # What is beside the program.
    function Beside { @(Get-ChildItem $folder | Where-Object FullName -ne $feather | ForEach-Object Name) }
    # Puts version 0.1.0 back, alone in its folder.
    function Install-Old {
        Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
        New-Item -ItemType Directory -Force $folder | Out-Null
        Copy-Item "$work\0.1.0.exe" $feather
        [Releases]::Program = $good
        [Releases]::Signature = $signature
        [Releases]::Slowness = 0
        [Releases]::Broken = $false
    }
    # The window of the player that the player of this process number has started.
    function Next-Window([int] $before) {
        $script:next = $null
        $null = Wait-For {
            foreach ($one in (Processes | Where-Object Id -ne $before)) {
                try { $script:next = [Feather]::new($one.Id); return $true } catch { }
            }
            $false
        } 10
        if (-not $script:next) { throw 'no new window' }
        return $script:next
    }
    # Chooses an item of the right click menu, counted from its bottom: 1 is the daily check, 2 the check.
    function Choose-Last([int] $place) {
        $middle = Center
        Right-Click $middle.x $middle.y
        Menu-Keys (@('Up') * $place + 'Return')
        $null = Wait-For { -not (Menu-Up) }
    }
    function Update-Is([string] $words) { (Update-Text) -eq $words }
    # How often a program was asked for, and not only a signature.
    function Downloads { @([Releases]::Asked() -like '*/download/v*').Count }
    # As if the last check was long ago, and as if the hour is over after which a window looks at that.
    function Pass-A-Day { Set-Content $record '1 0.2.0' }
    function Pass-An-Hour { $w.Post(0x0113, 7, 0) }
    # The label can be there for a moment only, and long after the click.
    function Label-Is([string] $words) { Wait-For { (Label-Text) -eq $words } 10 }

    Install-Old
    With-Feather 'The daily check while a film plays' "`"$film`"" {
        Check 'the film plays' (Wait-For { Plays 'Hill walk 1.mkv' } 8)
        Hide-Controls
        Check 'its controls are away before the check' ((Alpha) -eq 0 -and -not (Test-Path $record))
        $script:seen = $false
        $found = Wait-For {
            $script:seen = $script:seen -or (Alpha) -gt 0 -or (Label-Text) -ne ''
            (Test-Path $record) -and (Get-Content $record -ErrorAction SilentlyContinue) -match ' 0\.2\.0$'
        } 15
        Check 'it finds the new version' $found
        foreach ($look in 1..20) {
            $script:seen = $script:seen -or (Alpha) -gt 0 -or (Label-Text) -ne ''
            Start-Sleep -Milliseconds 50
        }
        Check 'nothing of it shows over the film' (-not $script:seen -and (Update-Text) -eq '')
        # Without a move of the mouse before it, which would bring the controls.
        $button = Get-Part Update
        Press-Mouse ($button.x + $button.width / 2) ($button.y + $button.height / 2)
        Release-Mouse ($button.x + $button.width / 2) ($button.y + $button.height / 2)
        Start-Sleep -Milliseconds 500
        Check 'a click where the button hides does nothing, and only the signature was asked for' ("$([Releases]::Asked())" -eq '/latest/download/feather-player.exe.minisig') "$([Releases]::Asked())"
        Check 'the process that asked is gone' (Wait-For { (Processes).Count -eq 1 }) (Processes).Count
        Show-Controls
        Check 'the title bar has the button' (Wait-For { Update-Is 'Update to 0.2.0' }) (Update-Text)
        $button = Get-Part Update
        Move-Mouse ([int]($button.x + $button.width / 2)) ([int]($button.y + $button.height * 0.6))
        Check 'its tooltip says what it does' (Wait-For { (Tip-Text) -eq 'Installs while you go on' } 2) (Tip-Text)
        Shot 'update-available'
        # Paused, the controls stay.
        Key Space
        $size = $w.Client()
        $w.Resize(1, 1)
        Shot 'update-smallest'
        $button = Get-Part Update
        $close = Get-Part Minimize
        Check 'also in the smallest window, beside the caption buttons' ($button -and $button.x + $button.width -le $close.x -and $button.x -gt (Px 80)) "$($button.x)"
        $w.Resize($size.right, $size.bottom)
        # The top of the button belongs to the edge that sizes the window.
        $button = Get-Part Update
        Check 'a click on it is not a move of the window' ((Hit ($button.x + $button.width / 2) ($button.y + $button.height * 0.6)) -eq 1)

        Write-Host 'A download that is not the signed program'
        $changed = [byte[]] $good.Clone()
        $changed[$changed.Length / 2] = $changed[$changed.Length / 2] -bxor 1
        [Releases]::Program = $changed
        Click-Part Update
        Check 'it is refused' (Label-Is 'The download was not signed by Feather Player') (Label-Text)
        Check 'the button offers to try again' (Update-Is 'Try update again') (Update-Text)
        Shot 'update-failed'
        Choose-Last 2
        Check 'a check after a failure answers' (Label-Is 'Feather Player 0.2.0 is available') (Label-Text)
        Check 'and brings the update back' (Update-Is 'Update to 0.2.0') (Update-Text)
        Check 'the program is the old one, and alone' ((Is-Version '0.1.0') -and -not (Beside)) "$(Beside)"

        Write-Host 'The update'
        Key Space
        [Releases]::Program = $good
        [Releases]::Slowness = 40
        $at = Position
        Click-Part Update
        Check 'the button counts' (Wait-For { (Update-Text) -match '^Updating [1-9]\d? %$' }) (Update-Text)
        Move-Mouse 5 100
        Shot 'update-downloading'
        $button = Get-Part Update
        $x, $y = [int]($button.x + $button.width / 2), [int]($button.y + $button.height / 2)
        Move-Mouse $x $y
        Check 'the mouse goes down while it counts' ((Update-Text) -match '^Updating') (Update-Text)
        Press-Mouse $x $y
        Check 'it is ready' (Wait-For { Update-Is 'Restart to update' } 15) (Update-Text)
        Release-Mouse $x $y
        Start-Sleep -Seconds 1
        Check 'letting go then does not restart' (-not $w.HasExited() -and (Processes).Count -eq 1)
        Check 'the film played on' ((Position) -gt $at + 3 -and (Plays 'Hill walk 1.mkv')) (Position)
        Move-Mouse 5 100
        Shot 'update-ready'
        Check 'the new program is in place' (Is-Version '0.2.0')
        Check 'the old one is kept for now' ("$(Beside)" -eq "My pl$([char]0xE4)yer.feather-update-0.1.0.old.exe") "$(Beside)"
        Choose-Last 2
        Check 'a check now says to restart' (Label-Is 'Restart to update to 0.2.0') (Label-Text)
        Check 'and the button stays' (Update-Is 'Restart to update') (Update-Text)

        Write-Host 'The restart'
        # This film is too short for its place to be remembered.
        Click-Part Seek 0.5
        Check 'the film jumps' (Wait-For { Seen-Between 57 64 })
        Key Space
        Send-Char ']'
        Key Down
        Check 'and stands' (Wait-For { (Paused) -and (Seen) -ge 0 })
        $at = Position
        $volume = Volume
        $old = $w
        Click-Part Update
        Check 'the old window closes' (($code = $old.ExitCode(5000)) -eq 0) $code
        $w = Next-Window $old.Id
        $old.Dispose()
        Check 'the same file is open' (Wait-For { (Kind) -eq 'video' -and (Title-Is 'Hill walk 1.mkv') -and (Seen) -ge 0 } 8) $w.Title()
        Check 'at the same place, on the screen too' ([math]::Abs((Position) - $at) -lt 0.1 -and [math]::Abs((Seen) - $at) -lt 0.1) "$at, $(Position), $(Seen)"
        Check 'still paused' (Paused)
        Check 'at the same speed and volume' ((Speed) -eq 125 -and (Volume) -eq $volume) "$(Speed), $(Volume)"
        Check 'and the button is gone' (-not (Get-Part Update))
        Check 'the old program is deleted' (Wait-For { -not (Beside) } 10) "$(Beside)"
        Step-Aside $w

        Write-Host 'The menu'
        Choose-Last 2
        Check 'the new version says that it is up to date' (Label-Is 'Feather Player 0.2.0 is up to date') (Label-Text)
        Shot 'update-none'
        [Releases]::Broken = $true
        Choose-Last 2
        Check 'no answer is said so' (Label-Is 'Could not reach GitHub') (Label-Text)
        [Releases]::Broken = $false
        # A signature file that is missing or damaged says nothing about versions.
        Set-Content $record '1 0.9.0'
        foreach ($bad in $null, [Text.Encoding]::ASCII.GetBytes('not a signature')) {
            [Releases]::Signature = $bad
            Key Escape
            Choose-Last 2
            Check 'nor is an unreadable release taken for the latest' (Label-Is 'Could not read the latest release') (Label-Text)
            $null = Wait-For { (Label-Text) -eq '' } 8
        }
        Check 'and what was known stays' ((Get-Content $record) -eq '1 0.9.0') (Get-Content $record)
        [Releases]::Signature = $signature
        Remove-Item $record
        $before = [Releases]::Asked().Count
        Choose-Last 1
        # The choice is written a little later.
        Pass-An-Hour
        Start-Sleep -Seconds 2
        Check 'turning the daily check off counts at once' ([Releases]::Asked().Count -eq $before -and -not (Test-Path $record))
        Check 'the daily check can be turned off' (Wait-For { (Get-Content "$data\memory.txt" -ErrorAction SilentlyContinue) -contains "updates`t0" })
        Close-Feather
        $before = [Releases]::Asked().Count
        $w = Start-Feather '' -Keep
        # The daily check would come after 5 s.
        Start-Sleep -Seconds 7
        Check 'and stays off' ([Releases]::Asked().Count -eq $before -and -not (Test-Path $record))
        Close-Feather
    }

    Write-Host 'A window that stays open'
    Install-Old
    $downloads = Downloads
    $w = $first = Start-Feather ''
    $second = $null
    try {
        Check 'it knows of an update' (Wait-For { Update-Is 'Update to 0.2.0' } 15) (Update-Text)
        $before = [Releases]::Asked().Count
        Pass-An-Hour
        Start-Sleep -Seconds 2
        Check 'it does not ask again on the same day' ([Releases]::Asked().Count -eq $before)

        # The menu offers 0.2.0 when it opens.
        $middle = Center
        Right-Click $middle.x $middle.y
        [Releases]::Signature = Sign "$work\0.2.0.exe" '0.3.0'
        Pass-A-Day
        Pass-An-Hour
        Check 'the next day it asks again' (Wait-For { Update-Is 'Update to 0.3.0' } 15) (Update-Text)
        Check 'the menu is still open' (Menu-Up)
        Menu-Keys Up, Up, Up, Return
        $null = Wait-For { -not (Menu-Up) }
        Start-Sleep -Seconds 1
        Check 'an update that the menu did not offer is not installed' ((Update-Is 'Update to 0.3.0') -and (Downloads) -eq $downloads) (Update-Text)
        $middle = Center
        Right-Click $middle.x $middle.y
        Menu-Keys Up, Up, Up, Return
        Check 'and one that it offers is' (Wait-For { (Downloads) -eq $downloads + 1 -or (Update-Is 'Try update again') }) (Update-Text)

        $w = $second = Start-Feather '' -Keep
        Choose-Last 1
        Check 'another window turns the check off' (Wait-For { (Get-Content "$data\memory.txt" -ErrorAction SilentlyContinue) -contains "updates`t0" })
        Close-Feather
        $w = $first
        $before = [Releases]::Asked().Count
        Pass-A-Day
        Pass-An-Hour
        Start-Sleep -Seconds 2
        Check 'and this one does not ask any more' ([Releases]::Asked().Count -eq $before)
        Close-Feather
    }
    finally {
        foreach ($one in $first, $second) { if ($one) { $one.Dispose() } }
    }

    Install-Old
    $ends = Join-Path $work 'ends.exe'
    Add-Type -TypeDefinition 'public static class Ends { public static int Main() { return 3; } }' -OutputAssembly $ends -OutputType WindowsApplication
    [Releases]::Program = [IO.File]::ReadAllBytes($ends)
    [Releases]::Signature = Sign $ends '0.2.0'
    With-Feather 'A new program that ends at once' "`"$film`"" {
        Check 'the film plays' (Wait-For { Plays 'Hill walk 1.mkv' } 8)
        Check 'the update is found' (Wait-For { Show-Controls; Update-Is 'Update to 0.2.0' } 15) (Update-Text)
        Click-Part Update
        Check 'and installed' (Wait-For { Show-Controls; Update-Is 'Restart to update' } 15) (Update-Text)
        Click-Part Update
        Check 'the old window says that it did not start' (Label-Is 'The new version could not be started') (Label-Text)
        $at = Position
        Check 'it is still there, and the film goes on' (Wait-For { -not $w.HasExited() -and -not (Paused) -and (Plays 'Hill walk 1.mkv') -and (Position) -gt $at + 1 }) "$at, $(Position)"
        Close-Feather
    }

    Install-Old
    With-Feather 'Memory of an empty window' '' {
        Start-Sleep -Seconds 4
        $before = $w.PrivateMegabytes()
        Check 'the check runs' (Wait-For { Update-Is 'Update to 0.2.0' } 15)
        Shot 'update-empty'
        Start-Sleep -Seconds 5
        $checked = $w.PrivateMegabytes()
        Key Tab
        Key Tab
        Check 'Tab reaches the button' ((Focus) -eq $parts.Update) (Focus)
        Shot 'update-focus'
        Key Return
        Check 'and Enter presses it' (Wait-For { Update-Is 'Restart to update' } 15) (Update-Text)
        Start-Sleep -Seconds 5
        $updated = $w.PrivateMegabytes()
        Write-Host ('  before {0:N1} MB, after the check {1:N1} MB, after the update {2:N1} MB' -f $before, $checked, $updated)
        # What the button and its words take, once: 15 checks in a row take no more than one.
        Check 'the check leaves nothing behind' ($checked - $before -lt 1)
        Check 'nor does the update' ($updated - $before -lt 1)
        # Closed without a restart, the next start is the new version anyway.
        Close-Feather
    }

    Install-Old
    [Releases]::Slowness = 100
    With-Feather 'A window that is closed while it downloads' '' {
        Check 'the update is found' (Wait-For { Update-Is 'Update to 0.2.0' } 15) (Update-Text)
        Click-Part Update
        Check 'the download is under way, in a process of its own' (Wait-For { (Update-Text) -match '^Updating [1-9]' -and (Processes).Count -eq 2 }) (Update-Text)
        Close-Feather
        Check 'takes its download with it' (Wait-For { (Processes).Count -eq 0 } 2) (Processes).Count
        Check 'and leaves the program as it was' ((Is-Version '0.1.0') -and -not (Beside)) "$(Beside)"
    }

    Write-Host 'Two windows'
    Install-Old
    [Releases]::Slowness = 30
    $first = Start-Feather "`"$song`""
    $second = $null
    try {
        $second = Start-Feather '' -Keep
        foreach ($w in $first, $second) {
            # The one that did not have the turn for the daily check is asked to look.
            if (-not (Wait-For { Update-Is 'Update to 0.2.0' } 7)) { Choose-Last 2 }
            Check 'both know of the update' (Wait-For { Update-Is 'Update to 0.2.0' } 10) (Update-Text)
        }
        $w = $first
        Click-Part Update
        Check 'the first one downloads' (Wait-For { (Update-Text) -match '^Updating [1-9]' }) (Update-Text)
        $w = $second
        Click-Part Update
        Check 'the second one does not install at the same time' (Label-Is 'Another window is updating') (Label-Text)
        $w = $first
        Check 'the first one is not disturbed' (Wait-For { Update-Is 'Restart to update' } 15) (Update-Text)
        $w = $second
        Click-Part Update
        Check 'and then the second only needs a restart' (Wait-For { Update-Is 'Restart to update' } 10) (Update-Text)
        Check 'the new program is whole' (Is-Version '0.2.0')
        $w.Dispose()

        $w = $first
        $at = Position
        Check 'the song plays' ((Plays '02 Quiet Harbour.flac') -and $at -gt 0) $at
        Click-Part Update
        Check 'its window closes' (($code = $first.ExitCode(5000)) -eq 0) $code
        $w = Next-Window $first.Id
        Check 'music goes on after the restart' (Wait-For { (Plays '02 Quiet Harbour.flac') -and (Position) -gt $at -and -not (Paused) }) "$at, $(Position)"
        Check 'from where it was' ((Position) -lt $at + 5) "$at, $(Position)"
        Close-Feather
    }
    finally {
        foreach ($one in $w, $first, $second) { if ($one) { $one.Dispose() } }
    }

    Install-Old
    $user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
    icacls $folder /deny "${user}:(WD,AD)" | Out-Null
    try {
        With-Feather 'A folder that cannot be written' '' {
            Check 'the update is found' (Wait-For { Update-Is 'Update to 0.2.0' } 15) (Update-Text)
            $before = [Releases]::Asked().Count
            Click-Part Update
            Check 'is said so' (Label-Is 'Feather Player cannot write to its folder') (Label-Text)
            # A click would open the user's browser.
            Check 'the button leads to the download' (Update-Is 'Download 0.2.0') (Update-Text)
            Check 'and nothing was downloaded' ([Releases]::Asked().Count -eq $before)
            Shot 'update-no-access'
            Close-Feather
        }
    }
    finally {
        icacls $folder /remove:d $user | Out-Null
    }

    Remove-Item $folder -Recurse -Force
    Sum-Up
}
finally {
    [Releases]::Stop()
    # One that a failed check left.
    Processes | Stop-Process
}
