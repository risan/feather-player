# Reports the start time and the private working set of Wren (AC3, AC4).
# Needs a release build and the files of scripts/make-media.sh. Windows appear without taking focus.
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$wren = Join-Path $root 'target\release\wren.exe'
$media = Join-Path $root 'media'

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

    ProcessInfo info;
    FileStream output;
    public double StartMilliseconds;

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
        if (!CreateProcessW(program, command, IntPtr.Zero, IntPtr.Zero, logged, 0, IntPtr.Zero, null,
                ref startup, out info)) {
            throw new Win32Exception();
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
            found = name.ToString() == "Wren";
            return !found;
        }, IntPtr.Zero);
        return found;
    }

    public double PrivateMegabytes() {
        var counters = new Counters();
        counters.cb = (uint)Marshal.SizeOf(typeof(Counters));
        if (!GetProcessMemoryInfo(info.process, ref counters, counters.cb)) { throw new Win32Exception(); }
        if (WaitForSingleObject(info.process, 0) == 0) { throw new Exception("the player has exited"); }
        return counters.privateWorkingSet.ToUInt64() / 1048576.0;
    }

    public void Dispose() {
        TerminateProcess(info.process, 0);
        WaitForSingleObject(info.process, 5000);
        CloseHandle(info.process);
        CloseHandle(info.thread);
        if (output != null) { output.Dispose(); }
    }
}
"@

function Measure-Start([string] $arguments) {
    # The first run warms the file cache, and is not counted.
    $times = foreach ($run in 0..10) {
        $player = [Player]::new($wren, $arguments, $null)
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

function Measure-Empty {
    $player = [Player]::new($wren, '', $null)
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

# Plays a file and measures only while it plays as named: with the streams, the decoder and the
# sound card that the player says it uses.
function Measure-Playing([string] $file, [string] $video, [string] $decoder) {
    $log = Join-Path $root 'target\measure.txt'
    $ready = "open video=$video audio=true decoder=$decoder output=sound-card"
    $player = [Player]::new($wren, "--self-test `"$media\$file`" --seconds 30", $log)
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
'  music, MP3        ' + (Measure-Playing 'music.mp3' 'false' 'processor')
'  music, FLAC       ' + (Measure-Playing 'music.flac' 'false' 'processor')
'  music, big cover  ' + (Measure-Playing 'music_big_cover.mp3' 'false' 'processor')
'  1080p H.264       ' + (Measure-Playing 'sync_1080p.mkv' 'true' 'graphics-card')
'  4K HEVC 10-bit    ' + (Measure-Playing 'sync_4k10.mkv' 'true' 'graphics-card')
'  1080p, processor  ' + (Measure-Playing 'h264_10bit.mkv' 'true' 'processor')
