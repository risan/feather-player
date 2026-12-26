# Reports the start time and the private working set of Feather (AC3, AC4).
# Needs a release build and the files of scripts/make-media.sh. Windows appear without taking focus.
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$feather = Join-Path $root 'target\release\feather-player.exe'
$media = Join-Path $root 'media'

# Feather remembers things in a folder of this script's own, never in the user's. It starts with as many
# files as Feather keeps, all made up, which the empty window lists. It is muted.
$data = Join-Path $root 'target\measure-data'
Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $data | Out-Null
$remembered = @('feather 1', "volume`t1`t1") + @(1..50 | ForEach-Object {
        "file`t`t2538`t`t`tC:\made-up\A film with a name of a usual length $_.mkv"
    })
Set-Content -Path (Join-Path $data 'memory.txt') -Value $remembered -Encoding Ascii

Add-Type -TypeDefinition @"
using System;
using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public sealed class Player : IDisposable {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct StartupInfo {
        public int cb; public string reserved, desktop, title;
        public int x, y, width, height, columns, rows, fill, flags;
        public short showWindow, reserved2; public IntPtr reserved3, input, output, error;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInfo { public IntPtr process, thread; public int processId, threadId; }
    [StructLayout(LayoutKind.Sequential)]
    struct Counters {
        public uint cb, pageFaults;
        public UIntPtr peakWorkingSet, workingSet, peakPaged, paged, peakNonPaged, nonPaged,
            pagefile, peakPagefile, privateUsage, privateWorkingSet;
        public ulong sharedCommit;
    }
    delegate bool EnumWindowsProc(IntPtr window, IntPtr parameter);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string application, StringBuilder command, IntPtr pa, IntPtr ta,
        bool inherit, uint flags, IntPtr environment, string directory, ref StartupInfo startup,
        out ProcessInfo process);
    [DllImport("kernel32.dll", EntryPoint = "K32GetProcessMemoryInfo", SetLastError = true)]
    static extern bool GetProcessMemoryInfo(IntPtr process, ref Counters counters, uint size);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr process, uint code);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool SetHandleInformation(IntPtr handle, int mask, int flags);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc callback, IntPtr parameter);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int processId);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassNameW(IntPtr window, StringBuilder name, int length);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint flags, UIntPtr size);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr memory);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern uint RegisterWindowMessageW(string name);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", SetLastError = true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags,
        uint timeout, out IntPtr result);

    ProcessInfo info;
    IntPtr window;
    FileStream output;
    public double StartMilliseconds;
    public static string Data;

    // Starts the program, and measures the time until its window is visible. Its output goes to the
    // file `log`, if one is given.
    public Player(string program, string arguments, string log) {
        var startup = new StartupInfo { cb = Marshal.SizeOf(typeof(StartupInfo)), flags = 1, showWindow = 4 };
        var command = new StringBuilder("\"" + program + "\" " + arguments);
        bool logged = !string.IsNullOrEmpty(log);
        if (logged) {
            output = new FileStream(log, FileMode.Create, FileAccess.Write, FileShare.ReadWrite);
            var handle = output.SafeFileHandle.DangerousGetHandle();
            SetHandleInformation(handle, 1, 1);
            startup.flags |= 0x100;
            startup.output = handle;
            startup.error = handle;
        }
        var watch = Stopwatch.StartNew();
        // Feather remembers in this folder and never in the user's. The caller's own setting comes back.
        string before = Environment.GetEnvironmentVariable("FEATHER_DATA");
        Environment.SetEnvironmentVariable("FEATHER_DATA", Data);
        try {
            if (!CreateProcessW(program, command, IntPtr.Zero, IntPtr.Zero, logged, 0, IntPtr.Zero, null,
                    ref startup, out info)) {
                throw new Win32Exception();
            }
        }
        finally {
            Environment.SetEnvironmentVariable("FEATHER_DATA", before);
        }
        while (!HasWindow()) {
            if (watch.ElapsedMilliseconds > 10000) { Dispose(); throw new Exception("no window"); }
            Thread.Sleep(1);
        }
        StartMilliseconds = watch.Elapsed.TotalMilliseconds;
    }

    bool HasWindow() {
        bool found = false;
        EnumWindows((window, parameter) => {
            int id;
            GetWindowThreadProcessId(window, out id);
            if (id != info.processId || !IsWindowVisible(window)) { return true; }
            var name = new StringBuilder(64);
            GetClassNameW(window, name, name.Capacity);
            found = name.ToString() == "FeatherPlayer";
            if (found) { this.window = window; }
            return !found;
        }, IntPtr.Zero);
        return found;
    }

    // What Feather says about itself: 1 is the position in milliseconds, 5 the current file, 6 the number of files, 9 the kind.
    public long Query(int what) {
        IntPtr result;
        if (SendMessageTimeoutW(window, RegisterWindowMessageW("FeatherPlayer.Query"), (IntPtr)what, IntPtr.Zero,
                0, 5000, out result) == IntPtr.Zero) {
            throw new Win32Exception();
        }
        return result.ToInt64();
    }

    // Drops one file on the window, as Explorer does, without the mouse.
    public void Drop(string file) {
        var bytes = Encoding.Unicode.GetBytes(file + "\0\0");
        IntPtr memory = GlobalAlloc(0x42, (UIntPtr)(20 + bytes.Length));
        IntPtr data = GlobalLock(memory);
        Marshal.WriteInt32(data, 0, 20);
        Marshal.WriteInt32(data, 16, 1);
        Marshal.Copy(bytes, 0, IntPtr.Add(data, 20), bytes.Length);
        GlobalUnlock(memory);
        if (!PostMessageW(window, 0x0233, memory, IntPtr.Zero)) { throw new Win32Exception(); }
    }

    public double PrivateMegabytes() {
        var counters = new Counters();
        counters.cb = (uint)Marshal.SizeOf(typeof(Counters));
        if (!GetProcessMemoryInfo(info.process, ref counters, counters.cb)) { throw new Win32Exception(); }
        if (WaitForSingleObject(info.process, 0) == 0) { throw new Exception("the player has exited"); }
        return counters.privateWorkingSet.ToUInt64() / 1048576.0;
    }

    public void Dispose() {
        // Windows gives the numbers of closed handles out again, so they are closed once.
        if (info.process == IntPtr.Zero) { return; }
        TerminateProcess(info.process, 0);
        WaitForSingleObject(info.process, 5000);
        CloseHandle(info.process);
        CloseHandle(info.thread);
        info = new ProcessInfo();
        if (output != null) { output.Dispose(); }
    }
}
"@
[Player]::Data = $data

function Measure-Start([string] $arguments) {
    # The first run warms the file cache, and is not counted.
    $times = foreach ($run in 0..10) {
        $player = [Player]::new($feather, $arguments, $null)
        Start-Sleep -Milliseconds 300
        $player.Dispose()
        if ($run -gt 0) { $player.StartMilliseconds }
    }
    $sorted = @($times | Sort-Object)
    'median {0,5:N0} ms   worst {1,5:N0} ms' -f (($sorted[4] + $sorted[5]) / 2), $sorted[-1]
}

# The highest of the samples taken after 4, 8 and 12 seconds.
function Get-Highest($samples) {
    '{0,6:N1} MB' -f ($samples | Measure-Object -Maximum).Maximum
}

# A silent song in a folder of 10,000 names.
function Measure-Folder {
    $folder = Join-Path $root 'target\measure-folder'
    Remove-Item $folder -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory -Force $folder | Out-Null
    $song = Join-Path $folder '00000 silent.flac'
    Copy-Item "$media\drive\Songs\02 Quiet Harbour.flac" $song
    foreach ($number in 1..9999) {
        [IO.File]::Create(('{0}\{1:D5} a made-up name of a usual length.mp3' -f $folder, $number)).Dispose()
    }
    $player = [Player]::new($feather, "`"$song`"", $null)
    try {
        $samples = foreach ($sample in 1..3) {
            Start-Sleep -Seconds 4
            $player.PrivateMegabytes()
        }
        if ($player.Query(6) -ne 10000) { throw "the folder has $($player.Query(6)) files, not 10000" }
    }
    finally {
        $player.Dispose()
        Remove-Item $folder -Recurse -Force
    }
    Get-Highest $samples
}

# A silent video, and then a silent song in the same window.
function Measure-VideoThenMusic {
    $player = [Player]::new($feather, "`"$media\drive\Trips\Hill walk 1.mkv`"", $null)
    try {
        Start-Sleep -Seconds 4
        if ($player.Query(9) -ne 2) { throw 'the video never played' }
        $player.Drop("$media\drive\Songs\02 Quiet Harbour.flac")
        # The graphics driver gives back what the video took within some seconds.
        Start-Sleep -Seconds 8
        $samples = foreach ($sample in 1..3) {
            Start-Sleep -Seconds 4
            if ($player.Query(9) -ne 3) { throw 'the song does not play' }
            $player.PrivateMegabytes()
        }
    }
    finally {
        $player.Dispose()
    }
    Get-Highest $samples
}

function Measure-Empty {
    $player = [Player]::new($feather, '', $null)
    try {
        $samples = foreach ($sample in 1..3) {
            Start-Sleep -Seconds 4
            $player.PrivateMegabytes()
        }
    }
    finally {
        $player.Dispose()
    }
    Get-Highest $samples
}

# Plays music as a user does, with a full list of remembered files and the thread that writes it.
function Measure-Music([string] $file) {
    $player = [Player]::new($feather, "`"$file`"", $null)
    try {
        $before = 0
        $samples = foreach ($sample in 1..3) {
            Start-Sleep -Seconds 4
            if ($player.Query(9) -ne 3) { throw "$file does not play as music" }
            $position = $player.Query(1)
            if ($position -lt $before + 3000) { throw "$file stopped playing" }
            $before = $position
            $player.PrivateMegabytes()
        }
    }
    finally {
        $player.Dispose()
    }
    $files = @(Get-Content (Join-Path $data 'memory.txt') -Encoding UTF8) -match '^file'
    if ($files.Count -ne 50 -or -not $files[0].EndsWith("`t$file")) {
        throw "$file was not remembered as the newest of 50 files"
    }
    Get-Highest $samples
}

# A song whose name says video.
function Measure-Misnamed {
    $folder = Join-Path $root 'target\measure-folder'
    New-Item -ItemType Directory -Force $folder | Out-Null
    $song = Join-Path $folder 'A song.mp4'
    Copy-Item "$media\music.flac" $song
    try {
        Measure-Music $song
    }
    finally {
        Remove-Item $folder -Recurse -Force
    }
}

# Plays a video and measures only while it plays as named: with the streams, the decoder and the
# sound card that the player says it uses.
function Measure-Playing([string] $file, [string] $video, [string] $decoder) {
    $log = Join-Path $root 'target\measure.txt'
    $ready = "open video=$video audio=true decoder=$decoder output=sound-card"
    $player = [Player]::new($feather, "--self-test `"$media\$file`" --seconds 30", $log)
    try {
        $watch = [Diagnostics.Stopwatch]::StartNew()
        while (-not ($open = @(Get-Content $log) -match '^open ')) {
            if ($watch.Elapsed.TotalSeconds -gt 25) { throw "$file never played" }
            Start-Sleep -Milliseconds 100
        }
        if ($open[0] -ne $ready) { throw "$file plays as '$($open[0])', not as '$ready'" }

        $played = 0
        $samples = foreach ($sample in 1..3) {
            Start-Sleep -Seconds 4
            $lines = @(Get-Content $log)
            $now = @($lines -match '^playing ').Count
            if ($now -lt $played + 2 -or ($lines -match '^(summary|message) ')) {
                throw "$file stopped playing"
            }
            $played = $now
            $player.PrivateMegabytes()
        }
    }
    finally {
        $player.Dispose()
    }
    Get-Highest $samples
}

'Start to a visible window (warm, 10 runs)'
'  empty window      ' + (Measure-Start '')
'  with a video      ' + (Measure-Start "`"$media\h264_1080p.mkv`"")
'Private working set'
'  empty window      ' + (Measure-Empty)
'  music, MP3        ' + (Measure-Music "$media\music.mp3")
'  music, FLAC       ' + (Measure-Music "$media\music.flac")
'  music, big cover  ' + (Measure-Music "$media\music_big_cover.mp3")
'  music named MP4   ' + (Measure-Misnamed)
'  music, 10,000 names  ' + (Measure-Folder)
'  music after a video  ' + (Measure-VideoThenMusic)
'  1080p H.264       ' + (Measure-Playing 'sync_1080p.mkv' 'true' 'graphics-card')
'  4K HEVC 10-bit    ' + (Measure-Playing 'sync_4k10.mkv' 'true' 'graphics-card')
'  1080p, processor  ' + (Measure-Playing 'h264_10bit.mkv' 'true' 'processor')
Remove-Item $data -Recurse -Force
