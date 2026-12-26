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

    public static string[] Asked() { lock (asked) { return asked.ToArray(); } }

    public static void Serve(int port) {
        var listener = new TcpListener(IPAddress.Loopback, port);
        listener.Start();
        var waiting = new Thread(() => {
            while (true) {
                var client = listener.AcceptTcpClient();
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
    }
    foreach ($name in $names.Keys) { [Environment]::SetEnvironmentVariable($name, $names[$name]) }
    # Cargo reports its progress as errors, which must not end this script.
    $ErrorActionPreference = 'Continue'
    cargo build --release --locked --features test-update --target-dir "$root\target\update-build" 2>&1 |
        ForEach-Object { "$_" } | Out-File "$work\build.txt"
    if ($LASTEXITCODE -ne 0) { throw "the build failed, see $work\build.txt" }
    foreach ($name in $names.Keys) { [Environment]::SetEnvironmentVariable($name, $null) }
    Copy-Item "$root\target\update-build\release\feather-player.exe" "$work\$version.exe" -Force
}

Write-Host 'Building 0.1.0 and 0.2.0'
Build '0.1.0'
Build '0.2.0'
rsign sign -W -s $key -x "$work\0.2.0.sig" -c test -t 'feather-player 0.2.0' "$work\0.2.0.exe" | Out-Null
if ($LASTEXITCODE -ne 0) { throw 'no signature' }
[Releases]::Signature = [IO.File]::ReadAllBytes("$work\0.2.0.sig")
$good = [IO.File]::ReadAllBytes("$work\0.2.0.exe")

function Is-Version([string] $version) {
    (Get-FileHash $feather).Hash -eq (Get-FileHash "$work\$version.exe").Hash
}
# What is beside the program, without the DLLs that it may need.
function Beside { @(Get-ChildItem $folder | Where-Object Extension -ne '.dll' | Where-Object FullName -ne $feather | ForEach-Object Name) }
# Puts version 0.1.0 back, alone in its folder.
function Install-Old {
    Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $folder | Out-Null
    Copy-Item "$root\target\update-build\release\*.dll" $folder
    Copy-Item "$work\0.1.0.exe" $feather
    [Releases]::Program = $good
    [Releases]::Slowness = 0
    [Releases]::Broken = $false
}
function Processes { @(Get-Process | Where-Object { $_.Path -eq $feather }) }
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
    $null = Wait-For { $w.Find('#32768') -eq [IntPtr]::Zero }
}
function Update-Is([string] $words) { (Update-Text) -eq $words }
# The label can be there for a moment only, and long after the click.
function Label-Is([string] $words) { Wait-For { (Label-Text) -eq $words } 10 }

Write-Host 'The daily check while a film plays'
Install-Old
$w = Start-Feather "`"$film`""
try {
    $null = Wait-For { (Plays 'Hill walk 1.mkv') } 8
    Hide-Controls
    $seen = $false
    $found = Wait-For {
        $seen = $seen -or (Alpha) -gt 0 -or (Label-Text) -ne ''
        (Test-Path $record) -and (Get-Content $record -ErrorAction SilentlyContinue) -match ' 0\.2\.0$'
    } 15
    Check 'it finds the new version' $found
    foreach ($look in 1..20) {
        $seen = $seen -or (Alpha) -gt 0 -or (Label-Text) -ne ''
        Start-Sleep -Milliseconds 50
    }
    Check 'nothing of it shows over the film' (-not $seen -and (Update-Text) -eq '')
    Check 'only the signature was asked for, once' ("$([Releases]::Asked())" -eq '/latest/download/feather-player.exe.minisig') "$([Releases]::Asked())"
    Check 'the process that asked is gone' (Wait-For { (Processes).Count -eq 1 }) (Processes).Count
    Show-Controls
    Check 'the title bar has the button' (Wait-For { Update-Is 'Update to 0.2.0' }) (Update-Text)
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
    Check 'it is ready' (Wait-For { Move-Mouse 5 100; Move-Mouse 6 100; Update-Is 'Restart to update' } 15) (Update-Text)
    Check 'the film played on' ((Position) -gt $at + 3 -and (Plays 'Hill walk 1.mkv')) (Position)
    Move-Mouse 5 100
    Shot 'update-ready'
    Check 'the new program is in place' (Is-Version '0.2.0')
    Check 'the old one is kept for now' ("$(Beside)" -eq "My pl$([char]0xE4)yer-0.1.0.old.exe") "$(Beside)"

    Write-Host 'The restart'
    # This film is too short for its place to be remembered.
    Click-Part Seek 0.5
    $null = Wait-For { Seen-Between 57 64 }
    Key Space
    Send-Char ']'
    Key Down
    $null = Wait-For { (Seen) -ge 0 }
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
    Choose-Last 1
    Check 'the daily check can be turned off' (Wait-For { (Get-Content "$data\memory.txt") -contains "updates`t0" })
    Close-Feather
    Remove-Item $record
    $before = [Releases]::Asked().Count
    $w = Start-Feather '' -Keep
    Start-Sleep -Seconds 8
    Check 'and stays off' ([Releases]::Asked().Count -eq $before -and -not (Test-Path $record))
    Close-Feather
}
finally {
    $w.Dispose()
}

Write-Host 'Memory of an empty window'
Install-Old
$w = Start-Feather ''
try {
    Start-Sleep -Seconds 4
    $before = $w.PrivateMegabytes()
    Check 'the check runs' (Wait-For { Update-Is 'Update to 0.2.0' } 15)
    Shot 'update-empty'
    Start-Sleep -Seconds 5
    $checked = $w.PrivateMegabytes()
    Key Tab
    Key Tab
    Check 'Tab reaches the button' ($w.Query(8, 0) -eq 17) ($w.Query(8, 0))
    Shot 'update-focus'
    Key Return
    Check 'and Enter presses it' (Wait-For { Update-Is 'Restart to update' } 15) (Update-Text)
    Start-Sleep -Seconds 5
    $updated = $w.PrivateMegabytes()
    Write-Host ('  before {0:N1} MB, after the check {1:N1} MB, after the update {2:N1} MB' -f $before, $checked, $updated)
    Check 'the check leaves nothing behind' ($checked - $before -lt 0.7)
    Check 'nor does the update' ($updated - $before -lt 0.7)
    # Closed without a restart, the next start is the new version anyway.
    Close-Feather
}
finally {
    $w.Dispose()
}

Write-Host 'A window that is closed while it downloads'
Install-Old
[Releases]::Slowness = 100
$w = Start-Feather ''
try {
    $null = Wait-For { Update-Is 'Update to 0.2.0' } 15
    Click-Part Update
    $null = Wait-For { (Update-Text) -match '^Updating [1-9]' }
    Close-Feather
    Check 'takes its download with it' (Wait-For { (Processes).Count -eq 0 } 2) (Processes).Count
    Check 'and leaves the program as it was' ((Is-Version '0.1.0') -and -not (Beside)) "$(Beside)"
}
finally {
    $w.Dispose()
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
    foreach ($w in $first, $second) { Click-Part Update }
    Check 'the second one does not install at the same time' (Label-Is 'Another window is updating') (Label-Text)
    $w = $first
    Check 'the first one does' (Wait-For { Update-Is 'Restart to update' } 15) (Update-Text)
    $w = $second
    Click-Part Update
    Check 'and then the second only needs a restart' (Wait-For { Update-Is 'Restart to update' } 10) (Update-Text)
    Check 'the new program is whole' (Is-Version '0.2.0')
    $w.Dispose()

    $w = $first
    $at = Position
    Check 'the song plays' ((Plays '02 Quiet Harbour.flac') -and $at -gt 0) $at
    Click-Part Update
    $null = $first.ExitCode(5000)
    $w = Next-Window $first.Id
    Check 'music goes on after the restart' (Wait-For { (Plays '02 Quiet Harbour.flac') -and (Position) -gt $at -and -not (Paused) }) "$at, $(Position)"
    Check 'from where it was' ((Position) -lt $at + 5) "$at, $(Position)"
    Close-Feather
}
finally {
    foreach ($one in $w, $first, $second) { if ($one) { $one.Dispose() } }
}

Write-Host 'A folder that cannot be written'
Install-Old
$user = [Security.Principal.WindowsIdentity]::GetCurrent().Name
icacls $folder /deny "${user}:(WD,AD)" | Out-Null
$w = Start-Feather ''
try {
    $null = Wait-For { Update-Is 'Update to 0.2.0' } 15
    $before = [Releases]::Asked().Count
    Click-Part Update
    Check 'is said so' (Label-Is 'Feather Player cannot write to its folder') (Label-Text)
    # A click would open the user's browser.
    Check 'the button leads to the download' (Update-Is 'Download 0.2.0') (Update-Text)
    Check 'and nothing was downloaded' ([Releases]::Asked().Count -eq $before)
    Shot 'update-no-access'
    Close-Feather
}
finally {
    $w.Dispose()
    icacls $folder /remove:d $user | Out-Null
}

Remove-Item $folder -Recurse -Force
Sum-Up
