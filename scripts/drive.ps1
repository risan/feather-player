# Drives the release window with keyboard and mouse messages, and checks what happens (AC5, AC6).
# Needs a release build and the files of scripts/make-media.sh. Every message goes to Feather's own
# window: the real mouse is not moved, nothing is typed into other programs, and the window never
# takes the focus. All sound in these files is silent. Keep the mouse away from the window.
# With -Shots <folder>, pictures of the window are written there.
param([string] $Shots = '')
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$feather = Join-Path $root 'target\release\feather-player.exe'
$trips = Join-Path $root 'media\drive\Trips'
$songs = Join-Path $root 'media\drive\Songs'
$film = Join-Path $root 'media\drive\Film\Evening ferry.mkv'
$words = Join-Path $root 'media\drive\Other\extra words.srt'
$long = Join-Path $root 'media\drive\Long\Long crossing.mkv'

# Feather remembers things in a folder of this script's own, never in the user's. Each window that this
# script starts gets it.
$data = Join-Path $root 'target\drive-data'
$remembered = Join-Path $data 'memory.txt'
# The user's own file, which must not be touched. Only its time is looked at.
$own = Join-Path $env:LOCALAPPDATA 'Feather Player\memory.txt'
function Own-Time { if (Test-Path $own) { (Get-Item $own).LastWriteTimeUtc.Ticks } else { 'none' } }
$ownBefore = Own-Time

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Drawing, System.Core -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.IO.Pipes;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

// A file behind a named pipe, which cannot be moved in: every reader gets it from its start.
public static class PipeFile {
    public static void Serve(string name, string file) {
        var data = File.ReadAllBytes(file);
        var waiting = new Thread(() => {
            while (true) {
                var pipe = new NamedPipeServerStream(name, PipeDirection.Out,
                    NamedPipeServerStream.MaxAllowedServerInstances);
                pipe.WaitForConnection();
                var sending = new Thread(() => {
                    try { pipe.Write(data, 0, data.Length); pipe.WaitForPipeDrain(); }
                    catch (IOException) { }
                    pipe.Dispose();
                });
                sending.IsBackground = true;
                sending.Start();
            }
        });
        waiting.IsBackground = true;
        waiting.Start();
    }
}

public sealed class Feather : IDisposable {
    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct StartupInfo {
        public int cb; public string reserved, desktop, title;
        public int x, y, width, height, columns, rows, fill, flags;
        public short showWindow, reserved2; public IntPtr reserved3, input, output, error;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct ProcessInfo { public IntPtr process, thread; public int processId, threadId; }
    [StructLayout(LayoutKind.Sequential)]
    public struct Rect { public int left, top, right, bottom; }
    [StructLayout(LayoutKind.Sequential)]
    public struct Point { public int x, y; }
    delegate bool EnumWindowsProc(IntPtr window, IntPtr parameter);

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string application, StringBuilder command, IntPtr pa, IntPtr ta,
        bool inherit, uint flags, IntPtr environment, string directory, ref StartupInfo startup,
        out ProcessInfo process);
    [DllImport("kernel32.dll")] static extern bool TerminateProcess(IntPtr process, uint code);
    [DllImport("kernel32.dll")] static extern uint WaitForSingleObject(IntPtr handle, uint milliseconds);
    [DllImport("kernel32.dll")] static extern bool GetExitCodeProcess(IntPtr process, out uint code);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr handle);
    [DllImport("kernel32.dll")] static extern bool SetHandleInformation(IntPtr handle, int mask, int flags);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("kernel32.dll")] static extern IntPtr GlobalAlloc(uint flags, UIntPtr size);
    [DllImport("kernel32.dll")] static extern IntPtr GlobalLock(IntPtr memory);
    [DllImport("kernel32.dll")] static extern bool GlobalUnlock(IntPtr memory);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindowsProc callback, IntPtr parameter);
    [DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr parent, EnumWindowsProc callback, IntPtr parameter);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out int processId);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr window);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetClassNameW(IntPtr window, StringBuilder name, int length);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern int GetWindowTextW(IntPtr window, StringBuilder text, int length);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    static extern uint RegisterWindowMessageW(string name);
    [DllImport("user32.dll")] static extern bool PostMessageW(IntPtr window, uint message, IntPtr w, IntPtr l);
    [DllImport("user32.dll", SetLastError = true)]
    static extern IntPtr SendMessageTimeoutW(IntPtr window, uint message, IntPtr w, IntPtr l, uint flags,
        uint timeout, out IntPtr result);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW", CharSet = CharSet.Unicode)]
    static extern IntPtr SendText(IntPtr window, uint message, IntPtr w, string text, uint flags,
        uint timeout, out IntPtr result);
    [DllImport("user32.dll", EntryPoint = "SendMessageTimeoutW")]
    static extern IntPtr SendRect(IntPtr window, uint message, IntPtr w, ref Rect l, uint flags,
        uint timeout, out IntPtr result);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr window, ref Point point);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [StructLayout(LayoutKind.Sequential)] struct LastInput { public uint cb, time; }
    [DllImport("user32.dll")] static extern bool GetLastInputInfo(ref LastInput input);
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] static extern bool GetKeyboardState(byte[] keys);
    [DllImport("user32.dll")] static extern bool SetKeyboardState(byte[] keys);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr window, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern bool SetProcessDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] static extern uint GetDpiForWindow(IntPtr window);

    ProcessInfo info;
    FileStream output;
    public IntPtr Window;
    public static string Data;
    readonly uint query = RegisterWindowMessageW("FeatherPlayer.Query");

    static Feather() { SetProcessDpiAwarenessContext((IntPtr)(-4)); }

    // Started without the focus, as a window that opens behind the user's work. Its output goes
    // to the file `log`, if one is given.
    public Feather(string program, string arguments, string log) {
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
        var watch = Stopwatch.StartNew();
        while ((Window = Find("FeatherPlayer")) == IntPtr.Zero) {
            if (watch.ElapsedMilliseconds > 10000) { Dispose(); throw new Exception("no window"); }
            Thread.Sleep(10);
        }
    }

    public int Id { get { return info.processId; } }
    public double Scale { get { return GetDpiForWindow(Window) / 96.0; } }

    // A visible top level window of this class that belongs to the player.
    public IntPtr Find(string wanted) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((window, parameter) => {
            int id;
            GetWindowThreadProcessId(window, out id);
            if (id != info.processId || !IsWindowVisible(window)) { return true; }
            var name = new StringBuilder(64);
            GetClassNameW(window, name, name.Capacity);
            if (name.ToString() != wanted) { return true; }
            found = window;
            return false;
        }, IntPtr.Zero);
        return found;
    }

    // The box for the file name in the open dialog: the edit inside its combo box.
    public static IntPtr FileNameBox(IntPtr dialog) {
        IntPtr found = IntPtr.Zero;
        EnumChildWindows(dialog, (window, parameter) => {
            var name = new StringBuilder(64);
            GetClassNameW(window, name, name.Capacity);
            if (name.ToString() != "ComboBoxEx32" || !IsWindowVisible(window)) { return true; }
            EnumChildWindows(window, (child, unused) => {
                var inner = new StringBuilder(64);
                GetClassNameW(child, inner, inner.Capacity);
                if (inner.ToString() == "Edit") { found = child; return false; }
                return true;
            }, IntPtr.Zero);
            return found == IntPtr.Zero;
        }, IntPtr.Zero);
        return found;
    }

    public static void SetText(IntPtr window, string text) {
        IntPtr result;
        SendText(window, 0x000C, IntPtr.Zero, text, 2, 5000, out result);
    }

    public void PostTo(IntPtr window, uint message, long w, long l) {
        PostMessageW(window, message, (IntPtr)w, (IntPtr)l);
    }

    public void Post(uint message, long w, long l) { PostTo(Window, message, w, l); }

    public long Send(uint message, long w, long l) {
        IntPtr result;
        if (SendMessageTimeoutW(Window, message, (IntPtr)w, (IntPtr)l, 2, 5000, out result) == IntPtr.Zero) {
            throw new Exception("the window does not answer");
        }
        return result.ToInt64();
    }

    public long Query(int what, long which) { return Send(query, what, which); }

    // Tells the window that the user drags its right edge.
    public void Sizing() {
        Rect rect;
        IntPtr result;
        GetWindowRect(Window, out rect);
        if (SendRect(Window, 0x0214, (IntPtr)2, ref rect, 2, 5000, out result) == IntPtr.Zero) {
            throw new Exception("the window does not answer");
        }
    }

    public string Title() {
        var text = new StringBuilder(512);
        GetWindowTextW(Window, text, text.Capacity);
        return text.ToString();
    }

    public Rect Client() { Rect rect; GetClientRect(Window, out rect); return rect; }
    public Point ToScreen(int x, int y) {
        var point = new Point { x = x, y = y };
        ClientToScreen(Window, ref point);
        return point;
    }

    public void Resize(int width, int height) {
        SetWindowPos(Window, IntPtr.Zero, 0, 0, width, height, 0x0002 | 0x0004 | 0x0010);
    }

    public void MoveTo(int x, int y) {
        SetWindowPos(Window, IntPtr.Zero, x, y, 0, 0, 0x0001 | 0x0004 | 0x0010);
    }

    public bool HasRealPointer() {
        Point point; Rect rect;
        GetCursorPos(out point);
        GetWindowRect(Window, out rect);
        return point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom;
    }

    public bool HasFocus() {
        int id;
        GetWindowThreadProcessId(GetForegroundWindow(), out id);
        return id == info.processId;
    }

    // Sends a key while Ctrl or Shift count as held, for the window's thread alone.
    public void Chord(int modifier, int key, bool wait) {
        int id;
        uint other = GetWindowThreadProcessId(Window, out id), mine = GetCurrentThreadId();
        if (!AttachThreadInput(mine, other, true)) { throw new Exception("cannot attach"); }
        var before = new byte[256];
        var held = new byte[256];
        try {
            GetKeyboardState(before);
            Array.Copy(before, held, 256);
            held[modifier] = 0x80;
            SetKeyboardState(held);
            if (wait) { Send(0x0100, key, 0); }
            else { Post(0x0100, key, 0); Thread.Sleep(1000); }
        }
        finally {
            SetKeyboardState(before);
            AttachThreadInput(mine, other, false);
        }
    }

    // Hands the window the files as Explorer's drop does.
    public void Drop(string[] files) {
        var names = string.Join("\0", files) + "\0\0";
        var bytes = Encoding.Unicode.GetBytes(names);
        IntPtr memory = GlobalAlloc(0x42, (UIntPtr)(20 + bytes.Length));
        IntPtr data = GlobalLock(memory);
        Marshal.WriteInt32(data, 0, 20);
        Marshal.WriteInt32(data, 16, 1);
        Marshal.Copy(bytes, 0, IntPtr.Add(data, 20), bytes.Length);
        GlobalUnlock(memory);
        Post(0x0233, memory.ToInt64(), 0);
    }

    // The window's own picture, not the screen's.
    public void Capture(string path) {
        var rect = Client();
        using (var bitmap = new Bitmap(rect.right, rect.bottom))
        using (var graphics = Graphics.FromImage(bitmap)) {
            var dc = graphics.GetHdc();
            bool done = PrintWindow(Window, dc, 3);
            graphics.ReleaseHdc(dc);
            if (!done) { throw new Exception("PrintWindow failed"); }
            bitmap.Save(path);
        }
    }

    // Seconds since somebody used the real mouse or keyboard, which posted messages do not count as.
    public static double SinceInput() {
        var input = new LastInput { cb = 8 };
        GetLastInputInfo(ref input);
        return unchecked((uint)Environment.TickCount - input.time) / 1000.0;
    }

    public bool HasExited() { return WaitForSingleObject(info.process, 0) == 0; }

    public int ExitCode(int milliseconds) {
        if (WaitForSingleObject(info.process, (uint)milliseconds) != 0) { return -1; }
        uint code;
        GetExitCodeProcess(info.process, out code);
        return (int)code;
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
[Feather]::Data = $data

$script:failures = @()
$script:checks = 0

function Check([string] $name, [bool] $passed, [string] $found = '') {
    $script:checks++
    if ($passed) {
        Write-Host "  ok    $name"
    }
    else {
        $script:failures += $name
        # The real mouse over a menu, or a click elsewhere, disturbs some checks.
        $used = [Feather]::SinceInput()
        $who = if ($used -lt 10) { " (somebody used the PC $([math]::Round($used, 1)) s ago)" }
        Write-Host "  FAIL  $name $found$who"
    }
}

# Waits until the script block is true, and reports whether it got there.
function Wait-For([scriptblock] $condition, [double] $seconds = 5) {
    $watch = [Diagnostics.Stopwatch]::StartNew()
    do {
        if (& $condition) { return $true }
        Start-Sleep -Milliseconds 50
    } while ($watch.Elapsed.TotalSeconds -lt $seconds)
    return $false
}

function Flag([int] $bit) { return [bool]($w.Query(2, 0) -band $bit) }
function Paused { Flag 1 }
function Ended { Flag 2 }
function Muted { Flag 4 }
function FullScreen { Flag 8 }
function ListOpen { Flag 16 }
function MenuOpen { Flag 32 }
function Shown { Flag 64 }
function Labelled { Flag 128 }
function Message { Flag 256 }
function Maximized { Flag 1024 }
function Volume { $w.Query(3, 0) }
function Speed { $w.Query(4, 0) }
function Current { $w.Query(5, 0) }
function Count { $w.Query(6, 0) }
function Kind { @('empty', 'opening', 'video', 'music')[$w.Query(9, 0)] }
function Position { $w.Query(1, 0) / 1000 }
# What the latest present put on the screen, and what the sound thread does.
function Alpha { $w.Query(14, 0) }
function Gain { $w.Query(15, 0) }
# The time of the picture on the screen since the latest seek, or -1 while there is none.
function Seen { $picture = $w.Query(16, 0); if ($picture -lt 0) { -1 } else { $picture / 1000 } }
function Tip { $w.Query(17, 0) }
function Told { [bool]$w.Query(18, 0) }
function Running { [bool]$w.Query(20, 0) }
function Seen-Between([double] $from, [double] $to) { $at = Seen; $at -ge $from -and $at -lt $to }
# The named file is the one that plays: its sound or picture moves, and a video shows its picture.
function Plays([string] $name) {
    (Title-Is $name) -and (Running) -and ((Kind) -ne 'video' -or (Seen) -ge 0)
}
# Pixels for a length in the design's units.
function Px([double] $units) { [int][math]::Round($units * $w.Scale) }

$parts = @{ Minimize = 1; Maximize = 2; Close = 3; Seek = 4; Play = 5; Previous = 6; Next = 7; Mute = 8
    Volume = 9; Time = 10; Speed = 11; Files = 12; FullScreen = 13; Open = 14; List = 15; Tracks = 16
}
$keys = @{ Space = 0x20; Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Home = 0x24; Escape = 0x1B
    Return = 0x0D; Tab = 0x09; Back = 0x08; PageUp = 0x21; PageDown = 0x22; F11 = 0x7A
    K = 0x4B; M = 0x4D; F = 0x46; N = 0x4E; P = 0x50; L = 0x4C; O = 0x4F; T = 0x54; S = 0x53; A = 0x41
    G = 0x47; H = 0x48
}

function Get-Part($name) {
    $code = if ($name -is [int]) { $name } else { $parts[$name] }
    $packed = $w.Query(7, $code)
    if ($packed -eq 0) { return $null }
    [pscustomobject]@{
        x = $packed -band 0xffff; y = ($packed -shr 16) -band 0xffff
        width = ($packed -shr 32) -band 0xffff; height = ($packed -shr 48) -band 0xffff
    }
}
function At([int] $x, [int] $y) { return (($y -band 0xffff) -shl 16) -bor ($x -band 0xffff) }
function Move-Mouse([int] $x, [int] $y, [int] $held = 0) { $null = $w.Send(0x0200, $held, (At $x $y)) }
function Press-Mouse([int] $x, [int] $y) { $null = $w.Send(0x0201, 1, (At $x $y)) }
function Release-Mouse([int] $x, [int] $y) { $null = $w.Send(0x0202, 0, (At $x $y)) }
function Click([int] $x, [int] $y) { Move-Mouse $x $y; Press-Mouse $x $y; Release-Mouse $x $y }
# A click on a part, at this far across it.
function Click-Part($name, [double] $across = 0.5) {
    # The controls of a video must be there to be clicked.
    Move-Mouse 5 100; Move-Mouse 6 100
    $part = Get-Part $name
    if (-not $part) { Check "$name is there" $false; return }
    Click ([int]($part.x + $part.width * $across)) ([int]($part.y + $part.height / 2))
}
function Key([string] $name) { $null = $w.Send(0x0100, $keys[$name], 0) }
function Send-Char([char] $character) { $null = $w.Send(0x0102, [int]$character, 0) }
function Control-Key([string] $name, [switch] $Posted) { $w.Chord(0x11, $keys[$name], -not $Posted) }
function Shift-Key([string] $name) { $w.Chord(0x10, $keys[$name], $true) }
function Center { $c = $w.Client(); [pscustomobject]@{ x = [int]($c.right / 2); y = [int]($c.bottom / 2) } }
function Hit([int] $x, [int] $y) {
    $screen = $w.ToScreen($x, $y)
    $w.Send(0x0084, 0, (At $screen.x $screen.y))
}
function Caption($name, [int] $code) {
    $part = Get-Part $name
    $screen = $w.ToScreen($part.x + $part.width / 2, $part.y + $part.height / 2)
    $null = $w.Send(0x00A1, $code, (At $screen.x $screen.y))
    $null = $w.Send(0x00A2, $code, (At $screen.x $screen.y))
}
function Shot([string] $name) {
    if ($Shots) {
        New-Item -ItemType Directory -Force $Shots | Out-Null
        Start-Sleep -Milliseconds 400
        $w.Capture((Join-Path $Shots "$name.png"))
    }
}
# The real pointer would act on the controls, so the window moves away from it.
function Step-Aside($player) {
    $work = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
    $right = $work.Right - 800
    $bottom = $work.Bottom - 600
    foreach ($place in @(@(($work.Left + 40), ($work.Top + 40)), @($right, ($work.Top + 40)),
            @(($work.Left + 40), $bottom), @($right, $bottom))) {
        if (-not $player.HasRealPointer()) { break }
        $player.MoveTo($place[0], $place[1])
    }
}
# Each window starts with nothing remembered, unless it is told to keep what the last one left.
# -InPlace leaves the window where it opens, even under the real pointer.
function Start-Feather([string] $arguments, [string] $log = '', [switch] $Keep, [switch] $InPlace) {
    if (-not $Keep) { Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue }
    $player = [Feather]::new($feather, $arguments, $log)
    if (-not $InPlace) { Step-Aside $player }
    return $player
}
function Loaded([string] $module) {
    @(Get-Process -Id $w.Id | ForEach-Object Modules | Where-Object ModuleName -like "$module*").Count -gt 0
}
function Title-Is([string] $name) { $w.Title() -eq "$name - Feather Player" }
# Words that the latest present drew, and not what was asked for.
function Drawn-Text([int] $which) {
    $text = New-Object System.Text.StringBuilder
    foreach ($at in 0..2000) {
        $unit = $w.Query(21, ($which -shl 16) -bor $at)
        if ($unit -lt 0) { break }
        $null = $text.Append([char] $unit)
    }
    $text.ToString().TrimEnd("`n")
}
function Subtitle { Drawn-Text 0 }
function Menu-Text { Drawn-Text 1 }
function Recent-Text { Drawn-Text 2 }
function Label-Text { Drawn-Text 3 }
function Menu-Lines { @((Menu-Text) -split "`n") }
# Where the latest present drew the subtitle (0) or the picture (1).
function Drawn-Box([int] $which) {
    $packed = $w.Query(22, $which)
    [pscustomobject]@{
        x = $packed -band 0xffff; y = ($packed -shr 16) -band 0xffff
        width = ($packed -shr 32) -band 0xffff; height = ($packed -shr 48) -band 0xffff
    }
}
# Clicks the line of the tracks menu with these words. -Subtitle takes the one among the subtitles.
# -Posted is for a line that opens a dialog, which runs inside the handling of the click.
function Choose([string] $line, [switch] $Subtitle, [switch] $Posted) {
    Click-Part Tracks
    $null = Wait-For { (Menu-Text) -match 'Subtitles' }
    $lines = Menu-Lines
    $second = [Array]::IndexOf($lines, 'Subtitles')
    $from = if ($Subtitle) { $second } else { 0 }
    $row = [Array]::IndexOf($lines, $line, $from)
    # The line between sound and subtitles is a row without words.
    if ($row -ge 0 -and $lines[0] -eq 'Sound' -and $row -ge $second) { $row++ }
    $item = if ($row -ge 0) { Get-Part (100 + $row) }
    if (-not $item) { Check "the menu has $line" $false (Menu-Text); Key Escape; return }
    if (-not $Posted) { Click ($item.x + 20) ($item.y + $item.height / 2); return }
    $place = At ($item.x + 20) ($item.y + $item.height / 2)
    $w.Post(0x0201, 1, $place)
    $w.Post(0x0202, 0, $place)
}
# Tells a window that never closed from a process that does not end.
function How-It-Is([int] $code) {
    if ($code -ne -1) { return "exit code $code" }
    if ($w.Find('FeatherPlayer') -ne [IntPtr]::Zero) { return "the window is there, '$($w.Title())'" }
    "the window is gone, $((Get-Process -Id $w.Id).Threads.Count) threads are left"
}
function Close-Feather {
    Caption Close 20
    Check 'it closes' (($code = $w.ExitCode(5000)) -eq 0) (How-It-Is $code)
    $w.Dispose()
}
function Show-Controls { Move-Mouse 5 100; Move-Mouse 6 100; $null = Wait-For { (Alpha) -eq 100 } }
function Hide-Controls { $null = $w.Send(0x02A3, 0, 0); $null = Wait-For { (Alpha) -eq 0 } 6 }
function Right-Click([int] $x, [int] $y) {
    # The window can have grown under the real pointer, which would take the highlight of the menu.
    Step-Aside $w
    $w.Post(0x0204, 2, (At $x $y))
    $w.Post(0x0205, 0, (At $x $y))
    Check 'a right click opens a menu' (Wait-For { $w.Find('#32768') -ne [IntPtr]::Zero })
}
function Menu-Keys([string[]] $names) {
    foreach ($name in $names) { $w.Post(0x0100, $keys[$name], 0) }
}
# The colour of the window at these points, from its own picture.
function Colours($points) {
    $path = Join-Path $root 'target\drive-pixels.png'
    $w.Capture($path)
    $bitmap = [System.Drawing.Bitmap]::new($path)
    try {
        foreach ($point in $points) { $bitmap.GetPixel([int] $point[0], [int] $point[1]) }
    }
    finally {
        $bitmap.Dispose()
        Remove-Item $path
    }
}

$walk = 'Hill walk 1.mkv'

Write-Host 'Command line, a video'
$w = Start-Feather "`"$trips\$walk`""
try {
    Check 'the video opens' (Wait-For { (Kind) -eq 'video' -and (Plays $walk) -and (Position) -gt 0.2 }) (Kind)
    Check 'the title names it' (Title-Is $walk) $w.Title()
    Check 'the folder is listed without the text file' (Wait-For { (Count) -eq 4 }) (Count)
    $client = $w.Client()
    $monitor = [System.Windows.Forms.Screen]::FromHandle($w.Window)
    # The picture's own size, or what fits into 80 % of the work area.
    $fit = [math]::Min([math]::Min($monitor.WorkingArea.Width * 0.8 / 1280, $monitor.WorkingArea.Height * 0.8 / 720), 1)
    $wide = [math]::Max([int][math]::Round(1280 * $fit), (Px 360))
    $high = [math]::Max([int][math]::Round(720 * $fit), (Px 200))
    Check 'the window takes the size of the picture' ([math]::Abs($client.right - $wide) -le 1 -and [math]::Abs($client.bottom - $high) -le 1) "$($client.right)x$($client.bottom), not ${wide}x$high"
    Check 'the focus stays where it was' (-not $w.HasFocus())
    Check 'the speed filter is not loaded at normal speed' (-not (Loaded 'avfilter'))
    Step-Aside $w

    Write-Host 'Controls hide and come back'
    Check 'controls hide while it plays' (Wait-For { -not (Shown) } 4)
    $middle = Center
    Move-Mouse $middle.x $middle.y
    Check 'a mouse move shows them' (Shown)
    Check 'they hide after 2 s without movement' (Wait-For { -not (Shown) } 4)
    $play = Get-Part Play
    Move-Mouse ($play.x + 5) ($play.y + 5)
    Start-Sleep -Milliseconds 2600
    Check 'they stay while the mouse is over them' (Shown)
    Shot 'video-controls'
    $bar = Get-Part Seek
    Move-Mouse ([int]($bar.x + $bar.width * 0.6)) ([int]($bar.y + $bar.height / 2))
    Shot 'video-seek-hover'
    $files = Get-Part Files
    Move-Mouse ($files.x + 5) ($files.y + 5)
    Check 'a control shows its tooltip' (Wait-For { (Tip) -eq 12 } 2) (Tip)
    Shot 'video-tooltip'
    $speed = Get-Part Speed
    Click ($speed.x + 5) ($speed.y + 5)
    Start-Sleep -Milliseconds 900
    Check 'no tooltip covers an open menu' ((MenuOpen) -and (Tip) -eq 0) (Tip)
    Key Escape
    $null = $w.Send(0x02A3, 0, 0)
    Check 'leaving the window hides them' (Wait-For { -not (Shown) } 2)

    Write-Host 'Play and pause'
    Key Space
    Check 'Space pauses' (Paused)
    Check 'paused shows the controls' (Wait-For { Shown } 1)
    $at = Position
    Start-Sleep -Milliseconds 600
    Check 'a paused video stands still' ([math]::Abs((Position) - $at) -lt 0.05)
    $used = (Get-Process -Id $w.Id).TotalProcessorTime
    Start-Sleep -Seconds 3
    $used = ((Get-Process -Id $w.Id).TotalProcessorTime - $used).TotalMilliseconds
    Check 'and uses next to no processor time' ($used -le 50) "$used ms in 3 s"
    Key K
    Check 'K plays again' (-not (Paused))
    Check 'it moves again' (Wait-For { (Position) -gt $at + 0.3 })
    Click $middle.x $middle.y
    Check 'a click on the picture pauses' (Paused)
    Click $middle.x $middle.y
    Check 'and plays' (-not (Paused))
    Click-Part Play
    Check 'the button pauses' (Paused)
    Click-Part Play
    Check 'and plays' (-not (Paused))
    $null = $w.Send(0x0319, 0, (14 -shl 16))
    Check 'the media key pauses' (Paused)
    $null = $w.Send(0x0319, 0, (14 -shl 16))
    Check 'and plays' (-not (Paused))
    # The key itself, which Windows turns into the command above.
    $null = $w.Send(0x0100, 0xB3, 0)
    Check 'the media key of the keyboard pauses' (Paused)
    $null = $w.Send(0x0100, 0xB3, (1 -shl 30))
    Check 'and holding it does not switch again' (Paused)
    $null = $w.Send(0x0100, 0xB3, 0)
    Check 'and plays' (-not (Paused))

    Write-Host 'Seek'
    # Every check waits for the picture of the place on the screen, not for the clock that a seek
    # sets at once.
    Key Home
    Check 'Home goes to the start' (Wait-For { Seen-Between 0 1.5 }) (Seen)
    Key Right
    Check 'Right goes 5 s on' (Wait-For { Seen-Between 4.9 8 }) (Seen)
    Key Left
    Check 'Left goes 5 s back' (Wait-For { Seen-Between 0 4 }) (Seen)
    Control-Key Right
    Check 'Ctrl Right goes 60 s on' (Wait-For { Seen-Between 59.9 66 }) (Seen)
    Control-Key Left
    Check 'Ctrl Left goes 60 s back' (Wait-For { Seen-Between 0 8 }) (Seen)
    Click-Part Seek 0.5
    Check 'a click on the bar jumps there' (Wait-For { Seen-Between 57 64 }) (Seen)
    $bar = Get-Part Seek
    $y = [int]($bar.y + $bar.height / 2)
    Move-Mouse ($bar.x + 200) $y
    Press-Mouse ($bar.x + 200) $y
    foreach ($step in 3..8) {
        Move-Mouse ([int]($bar.x + $bar.width * $step / 10)) $y 1
        Start-Sleep -Milliseconds 40
    }
    Check 'the picture follows the drag' (Wait-For { Seen-Between 85 121 }) (Seen)
    Move-Mouse ([int]($bar.x + $bar.width * 0.25)) $y 1
    Release-Mouse ([int]($bar.x + $bar.width * 0.25)) $y
    Check 'letting go jumps to that place' (Wait-For { Seen-Between 26 33 }) (Seen)
    Press-Mouse ([int]($bar.x + $bar.width * 0.2)) $y
    Release-Mouse ([int]($bar.x + $bar.width * 0.6)) $y
    Check 'also to where it is let go without a move' (Wait-For { Seen-Between 68 76 }) (Seen)
    Key Space
    Check 'a paused picture catches up with the seek' (Wait-For { (Seen) -ge 0 -and [math]::Abs((Seen) - (Position)) -lt 0.1 })
    $before = Seen
    Send-Char '.'
    Check 'a full stop shows the next picture' (Wait-For { (Seen) - $before -gt 0.02 -and (Seen) - $before -lt 0.05 }) ((Seen) - $before)
    $before = Seen
    Send-Char ','
    Check 'a comma goes one picture back' (Wait-For { (Seen) -ge 0 -and $before - (Seen) -gt 0.02 -and $before - (Seen) -lt 0.05 }) ($before - (Seen))
    Key Space

    Write-Host 'Labels'
    # The mouse was last on the seek bar, which keeps the controls.
    $null = $w.Send(0x02A3, 0, 0)
    $null = Wait-For { -not (Shown) } 4
    Key Right
    Check 'a key says what it did while the controls are away' (Labelled)
    Check 'and leaves them away' (-not (Shown))
    Check 'the label goes after a second' (Wait-For { -not (Labelled) } 3)

    Write-Host 'Volume'
    # The loudness that the sound thread gives to the sound, in thousandths.
    function Loud { [int][math]::Round([math]::Pow((Volume) / 100, 3) * 1000) }
    Key Down
    Key Down
    Check 'Down turns the volume down' ((Volume) -eq 90) (Volume)
    Check 'and the sound with it' (Wait-For { [math]::Abs((Gain) - 729) -le 2 }) (Gain)
    Key Up
    Check 'Up turns it up' ((Volume) -eq 95) (Volume)
    Key M
    Check 'M mutes' ((Muted) -and (Wait-For { (Gain) -eq 0 })) (Gain)
    Key M
    Check 'and ends it' (-not (Muted) -and (Wait-For { (Gain) -gt 0 })) (Gain)
    Click-Part Mute
    Check 'the button mutes' (Muted)
    Click-Part Mute
    Click-Part Volume 0.3
    Check 'a click on the volume bar sets it' ((Volume) -gt 15 -and (Volume) -lt 40) (Volume)
    $knob = Get-Part Volume
    $y = [int]($knob.y + $knob.height / 2)
    Press-Mouse ([int]($knob.x + $knob.width * 0.3)) $y
    Move-Mouse ([int]($knob.x + $knob.width * 0.6)) $y 1
    $half = Volume
    Release-Mouse ([int]($knob.x + $knob.width * 0.8)) $y
    Check 'dragging the volume bar sets it, also where it is let go' ($half -gt 50 -and $half -lt 75 -and (Volume) -gt 80) "$half, $(Volume)"
    # The volume is asked for in whole percent, so the loudness is only roughly its cube.
    Check 'and the sound follows' (Wait-For { [math]::Abs((Gain) - (Loud)) -le 15 }) "$(Gain), $(Loud)"
    $at = Volume
    $screen = $w.ToScreen($middle.x, $middle.y)
    $null = $w.Send(0x020A, (-120 -shl 16), (At $screen.x $screen.y))
    Check 'the wheel turns it by 5 %' ((Volume) -eq $at - 5) (Volume)
    Key M

    Write-Host 'Speed'
    Send-Char ']'
    Check '] is faster' ((Speed) -eq 125) (Speed)
    Check 'the speed filter is loaded now' (Wait-For { Loaded 'avfilter' })
    Send-Char '['
    Send-Char '['
    Check '[ is slower' ((Speed) -eq 75) (Speed)
    Key Back
    Check 'Backspace is normal speed' ((Speed) -eq 100) (Speed)
    Click-Part Speed
    Check 'the speed button opens a menu' (MenuOpen)
    Shot 'video-speed-menu'
    $item = Get-Part 105
    Click ($item.x + 20) ($item.y + $item.height / 2)
    Check 'choosing 2x sets it' ((Speed) -eq 200) (Speed)
    Check 'and closes the menu' (-not (MenuOpen))
    Key Home
    $null = Wait-For { (Position) -gt 1 } 8
    $at = Position
    Start-Sleep -Seconds 3
    $passed = (Position) - $at
    Check 'twice the file passes at 2x' ($passed -gt 5.2 -and $passed -lt 6.8) $passed
    Check 'no message at another speed' (-not (Message))
    Key Back
    Click-Part Speed
    Key Down
    Key Return
    Check 'arrows and Enter choose in the menu' ((Speed) -eq 125) (Speed)
    Click-Part Speed
    Key Escape
    Check 'Esc closes the menu' (-not (MenuOpen))
    Key Back

    Write-Host 'Time'
    Click-Part Time
    Check 'a click on the time counts down' (Flag 512)
    Click-Part Time
    Check 'and back' (-not (Flag 512))

    Write-Host 'Full screen and the window'
    Key F
    $monitor = [System.Windows.Forms.Screen]::FromHandle($w.Window)
    $client = $w.Client()
    $corner = $w.ToScreen(0, 0)
    Check 'F fills the screen' ((FullScreen) -and $client.right -eq $monitor.Bounds.Width -and $client.bottom -eq $monitor.Bounds.Height -and $corner.x -eq $monitor.Bounds.X -and $corner.y -eq $monitor.Bounds.Y) "$($client.right)x$($client.bottom) at $($corner.x), $($corner.y)"
    Key Escape
    Check 'Esc leaves it' (-not (FullScreen))
    Key F11
    Check 'F11 fills the screen' (FullScreen)
    $null = $w.Send(0x0104, 0x0D, ((1 -shl 29) -bor (1 -shl 30)))
    Check 'a held Alt Enter does nothing' (FullScreen)
    $null = $w.Send(0x0104, 0x0D, (1 -shl 29))
    Check 'Alt Enter leaves it' (-not (FullScreen))
    Click-Part FullScreen
    Check 'the button fills the screen' (FullScreen)
    Click-Part FullScreen
    Check 'and leaves it' (-not (FullScreen))
    $playing = -not (Paused)
    Click $middle.x $middle.y
    $null = $w.Send(0x0203, 1, (At $middle.x $middle.y))
    Release-Mouse $middle.x $middle.y
    Check 'a double click fills the screen' (FullScreen)
    Check 'and leaves playing as it was' ((-not (Paused)) -eq $playing)
    Key Escape
    Move-Mouse $middle.x $middle.y
    Check 'the maximize button offers snap layouts' ((Hit ((Get-Part Maximize).x + 5) (Px 16)) -eq 9)
    Check 'the title bar moves the window' ((Hit 200 (Px 16)) -eq 2)
    Check 'the top edge resizes' ((Hit 200 1) -eq 12)
    Check 'the picture is not the title bar' ((Hit 200 (Px 160)) -eq 1)
    # Pressed on the button, let go on the title bar, then a release on the button alone.
    $button = Get-Part Maximize
    $screen = $w.ToScreen($button.x + 5, $button.y + (Px 16))
    $null = $w.Send(0x00A1, 9, (At $screen.x $screen.y))
    $null = $w.Send(0x00A2, 2, (At ($screen.x - (Px 100)) $screen.y))
    $null = $w.Send(0x00A2, 9, (At $screen.x $screen.y))
    Start-Sleep -Milliseconds 300
    Check 'a press that was let go elsewhere is over' (-not (Maximized))
    Caption Maximize 9
    Check 'it maximizes' (Wait-For { Maximized })
    $client = $w.Client()
    $work = [System.Windows.Forms.Screen]::FromHandle($w.Window).WorkingArea
    $corner = $w.ToScreen(0, 0)
    Check 'a maximized window keeps its edges on the screen' ($client.right -le $work.Width -and $client.bottom -le $work.Height -and $corner.x -ge $work.X -and $corner.y -ge $work.Y) "$($client.right)x$($client.bottom) at $($corner.x), $($corner.y)"
    Caption Maximize 9
    Check 'and restores' (Wait-For { -not (Maximized) })

    Write-Host 'Next, previous and the list'
    Key N
    Check 'N plays the next file' (Wait-For { (Current) -eq 1 -and (Plays 'Hill walk 2.mp4') }) $w.Title()
    Key P
    Check 'P goes back' (Wait-For { (Current) -eq 0 }) (Current)
    $null = Wait-For { (Position) -gt 3.5 } 8
    Key P
    Check 'past 3 s P goes to the start' (Wait-For { (Current) -eq 0 -and (Position) -lt 2 }) (Position)
    Key PageDown
    Key PageDown
    Check 'numbers count as numbers in the order' (Wait-For { Plays 'Hill walk 10.mkv' }) $w.Title()
    Key PageUp
    Check 'PageUp goes back' (Wait-For { Plays 'Hill walk 2.mp4' }) $w.Title()
    $null = Wait-For { (Kind) -eq 'video' }
    Click-Part Next
    Check 'the next button' (Wait-For { (Current) -eq 2 }) (Current)
    $null = Wait-For { (Kind) -eq 'video' }
    Click-Part Previous
    Check 'the previous button' (Wait-For { (Current) -eq 1 }) (Current)
    $null = $w.Send(0x0319, 0, (11 -shl 16))
    Check 'the next media key' (Wait-For { (Current) -eq 2 })
    $null = $w.Send(0x0319, 0, (12 -shl 16))
    Check 'the previous media key' (Wait-For { (Current) -eq 1 })
    Key P
    $null = Wait-For { (Current) -eq 0 -and (Plays $walk) }
    $null = Wait-For { (Position) -gt 1 } 3
    Key P
    Start-Sleep -Milliseconds 500
    Check 'previous does nothing in the first 3 s of the first file' ((Position) -gt 1.3) (Position)
    Key L
    Check 'L opens the list' (ListOpen)
    Shot 'video-list'
    $list = Get-Part List
    $full = Get-Part FullScreen
    Check 'the list stands beside the picture' ([math]::Abs($list.x + $list.width - $w.Client().right) -le 1 -and $full.x + $full.width -le $list.x) "list $($list.x)+$($list.width), full screen $($full.x)+$($full.width)"
    # The third row: below the header, two rows down.
    Click ($list.x + 40) ($list.y + (Px (31 + 2 * 27 + 13)))
    Check 'a click in the list plays that file' (Wait-For { (Current) -eq 2 }) (Current)
    Move-Mouse ($list.x + 40) ($list.y + (Px (31 + 3 * 27 + 13)))
    Check 'a long name shows in a tooltip' (Wait-For { (Tip) -eq 15 } 2) (Tip)
    Shot 'video-list-tooltip'
    Start-Sleep -Milliseconds 2600
    Check 'the controls stay while the mouse is over the list' ((Shown) -and (Alpha) -eq 100) (Alpha)
    Key Escape
    Check 'Esc closes the list' (-not (ListOpen))
    Click-Part Files
    Check 'the button opens it' (ListOpen)
    Click-Part Files
    Check 'and closes it' (-not (ListOpen))

    Write-Host 'Focus'
    Key Tab
    Check 'Tab puts the focus on the seek bar' ($w.Query(8, 0) -eq 4) ($w.Query(8, 0))
    Key Tab
    Shot 'video-focus'
    $paused = Paused
    Key Space
    Check 'Space presses the focused play button' ((Paused) -ne $paused)
    Key Return
    Check 'Enter presses it too' ((Paused) -eq $paused)
    Shift-Key Tab
    Check 'Shift Tab goes back' ($w.Query(8, 0) -eq 4) ($w.Query(8, 0))
    Key Escape
    Check 'Esc drops the focus' ($w.Query(8, 0) -eq 0)
    Key L
    foreach ($step in 1..12) {
        if ($w.Query(8, 0) -eq 15) { break }
        Key Tab
    }
    Check 'Tab reaches the list' ($w.Query(8, 0) -eq 15)
    $at = Current
    Key Up
    Key Return
    Check 'arrows and Enter play from the list' (Wait-For { (Current) -eq $at - 1 }) (Current)
    Key Escape
    Key Escape
    $null = Wait-For { (Kind) -eq 'video' }
    Key N
    $null = Wait-For { (Current) -eq $at -and (Kind) -eq 'video' }

    Write-Host 'The right click menu'
    Move-Mouse $middle.x $middle.y
    $paused = Paused
    $w.Post(0x0204, 2, (At $middle.x $middle.y))
    $w.Post(0x0205, 0, (At $middle.x $middle.y))
    Check 'a right click opens it' (Wait-For { $w.Find('#32768') -ne [IntPtr]::Zero })
    $w.Post(0x0100, $keys.Escape, 0)
    Check 'Esc closes it' (Wait-For { $w.Find('#32768') -eq [IntPtr]::Zero })
    $w.Post(0x0205, 0, (At $middle.x $middle.y))
    $null = Wait-For { $w.Find('#32768') -ne [IntPtr]::Zero }
    # The second item is play or pause.
    $w.Post(0x0100, $keys.Down, 0)
    $w.Post(0x0100, $keys.Down, 0)
    $w.Post(0x0100, $keys.Return, 0)
    Check 'choosing Play or Pause works' (Wait-For { (Paused) -ne $paused })
    if (Paused) { Key K }

    Write-Host 'The end of a video'
    Click-Part Seek 0.97
    Check 'a video stops at its end' (Wait-For { Ended } 8)
    Start-Sleep -Milliseconds 500
    Check 'and stays on its file' ((Current) -eq 2) (Current)
    Key Space
    Check 'play starts it again' (Wait-For { -not (Ended) -and (Position) -lt 3 })

    Write-Host 'Double clicks'
    Click-Part Seek 0.97
    $null = Wait-For { Ended } 8
    Click $middle.x $middle.y
    $null = $w.Send(0x0203, 1, (At $middle.x $middle.y))
    Release-Mouse $middle.x $middle.y
    Check 'a double click on a finished video fills the screen' (FullScreen)
    Check 'and leaves it at its end' (Wait-For { Ended } 3) (Position)
    Key Escape
    Key Space
    $null = Wait-For { Running }
    Move-Mouse $middle.x $middle.y
    Click-Part Speed
    $playing = -not (Paused)
    Click $middle.x ([int]($middle.y / 2))
    $null = $w.Send(0x0203, 1, (At $middle.x ([int]($middle.y / 2))))
    Release-Mouse $middle.x ([int]($middle.y / 2))
    Check 'a double click that closes the menu first does not pause' ((-not (Paused)) -eq $playing -and -not (MenuOpen))
    Key Escape

    Write-Host 'Narrow window'
    $w.Resize(100, 100)
    Start-Sleep -Milliseconds 300
    $client = $w.Client()
    Check 'the window has a smallest size' ($client.right -eq (Px 360) -and $client.bottom -eq (Px 200)) "$($client.right)x$($client.bottom)"
    Check 'a narrow window leaves out the volume bar and the speed' (-not (Get-Part Volume) -and -not (Get-Part Speed) -and (Get-Part Play) -and (Get-Part FullScreen))
    Move-Mouse 100 150
    Move-Mouse 101 150
    Shot 'video-narrow'
    Key K
    Send-Char ']'
    Check 'a key says what it did when its control is not there' (Labelled)
    Shot 'video-narrow-label'
    Send-Char '['
    Key K
    $w.Resize((Px 440), (Px 200))
    Start-Sleep -Milliseconds 300
    Click-Part Speed
    $hits = foreach ($choice in 100..105) { $item = Get-Part $choice; Hit ($item.x + $item.width / 2) ($item.y + $item.height / 2) }
    Check 'every speed can be clicked in the lowest window' (@($hits | Where-Object { $_ -ne 1 }).Count -eq 0) "$hits"
    Shot 'video-narrow-speed-menu'
    $w.Resize((Px 360), (Px 200))
    Check 'a window that loses the speed button closes its menu' (Wait-For { -not (MenuOpen) })
    Key P
    $null = Wait-For { (Kind) -eq 'video' -and (Position) -gt 0.3 }
    Check 'another file leaves the size alone' ($w.Client().right -eq (Px 360) -and $w.Client().bottom -eq (Px 200))
    Key N
    $null = Wait-For { (Kind) -eq 'video' -and (Position) -gt 0.3 }
    Key L
    $list = Get-Part List
    Check 'in a narrow window the list lies over the picture' ($list.x -lt (Get-Part FullScreen).x)
    Key Home
    Key L
    Key L
    # To the top, then down: the row under the mouse changes from a short name to the long one.
    $y = $list.y + (Px (31 + 60))
    $screen = $w.ToScreen($list.x + 20, $y)
    $null = $w.Send(0x020A, (600 -shl 16), (At $screen.x $screen.y))
    Move-Mouse ($list.x + 20) $y
    $null = $w.Send(0x020A, (-120 -shl 16), (At $screen.x $screen.y))
    Check 'the wheel scrolls the list' (Wait-For { $w.Query(19, 0) -gt 0 }) ($w.Query(19, 0))
    Check 'and the long name that comes under the mouse shows whole' (Wait-For { (Tip) -eq 15 } 2) (Tip)
    Shot 'video-narrow-list'
    Key L

    Write-Host 'Open dialog'
    Control-Key O -Posted
    Check 'Ctrl O opens the dialog' (Wait-For { $w.Find('#32770') -ne [IntPtr]::Zero })
    $dialog = $w.Find('#32770')
    Check 'the dialog leaves the focus alone' (-not $w.HasFocus())
    $box = [Feather]::FileNameBox($dialog)
    Check 'the dialog has its file name box' ($box -ne [IntPtr]::Zero)
    [Feather]::SetText($box, "$trips\Hill walk 2.mp4")
    $w.PostTo($dialog, 0x0111, 1, 0)
    Check 'the chosen file plays' (Wait-For { Title-Is 'Hill walk 2.mp4' } 8) $w.Title()
    if ($w.Find('#32770') -ne [IntPtr]::Zero) { $w.PostTo($w.Find('#32770'), 0x0010, 0, 0) }

    Write-Host 'Close'
    Caption Close 20
    Check 'the close button ends Feather' (($code = $w.ExitCode(5000)) -eq 0) (How-It-Is $code)
}
finally {
    $w.Dispose()
}

Write-Host 'Empty window, drop and music'
$w = Start-Feather ''
try {
    Check 'the empty window' ((Kind) -eq 'empty' -and (Get-Part Open) -and -not (Get-Part Play))
    $client = $w.Client()
    Check 'it is small' ($client.right -eq (Px 576) -and $client.bottom -eq (Px 220)) "$($client.right)x$($client.bottom)"
    Shot 'empty'
    Key Tab
    $w.Drop(@("$trips\Hill walk 2.mp4"))
    $w.Drop(@("$trips\$walk"))
    Check 'the second of two files that come at once plays' (Wait-For { Plays $walk } 8) $w.Title()
    Check 'and the button that had the focus is gone' ($w.Query(8, 0) -ne 14) ($w.Query(8, 0))
    $client = $w.Client()
    Check 'a second file leaves the size alone' ($client.right -eq (Px 576) -and $client.bottom -eq (Px 220)) "$($client.right)x$($client.bottom)"
} finally {
    $w.Dispose()
}

$w = Start-Feather ''
try {
    # The dialog runs inside the handling of the click, so it is posted and not waited for.
    $button = Get-Part Open
    $place = At ($button.x + 10) ($button.y + 10)
    $w.Post(0x0201, 1, $place)
    $w.Post(0x0202, 0, $place)
    Check 'the Open button opens the dialog' (Wait-For { $w.Find('#32770') -ne [IntPtr]::Zero })
    $w.PostTo($w.Find('#32770'), 0x0111, 2, 0)
    Check 'and it can be cancelled' (Wait-For { $w.Find('#32770') -eq [IntPtr]::Zero })

    $w.Drop(@("$songs\02 Quiet Harbour.flac"))
    Check 'a dropped file plays' (Wait-For { (Kind) -eq 'music' -and (Running) -and (Position) -gt 0.3 }) (Kind)
    $client = $w.Client()
    Check 'music keeps the small window' ($client.right -eq (Px 576) -and $client.bottom -eq (Px 220)) "$($client.right)x$($client.bottom)"
    Check 'its folder is the list' (Wait-For { (Count) -eq 4 }) (Count)
    Check 'music shows its controls' ((Shown) -and (Get-Part Play) -and -not (Get-Part FullScreen))
    Start-Sleep -Seconds 3
    Check 'and keeps showing them' (Shown)
    Shot 'music-cover'
    Key F
    Check 'music has no full screen' (-not (FullScreen))
    Click-Part Speed
    $hits = foreach ($choice in 100..105) { $item = Get-Part $choice; Hit ($item.x + $item.width / 2) ($item.y + $item.height / 2) }
    Check 'every speed of the small music window can be clicked' (@($hits | Where-Object { $_ -ne 1 }).Count -eq 0) "$hits"
    Shot 'music-speed-menu'
    $item = Get-Part 100
    Click ($item.x + 10) ($item.y + 10)
    Check 'the first choice sets its speed' ((Speed) -eq 50) (Speed)
    Key Back
    Key L
    Check 'the list makes a music window taller' (Wait-For { $w.Client().bottom -eq (Px 440) }) $w.Client().bottom
    Shot 'music-list'
    $w.Drop(@("$trips\$walk"))
    Check 'a video takes the room of the list back' (Wait-For { (Plays $walk) -and $w.Client().bottom -eq (Px 220) } 8) $w.Client().bottom
    $w.Drop(@("$songs\02 Quiet Harbour.flac"))
    Check 'and music makes it again' (Wait-For { (Plays '02 Quiet Harbour.flac') -and $w.Client().bottom -eq (Px 440) } 8) $w.Client().bottom
    $null = Wait-For { (Count) -eq 4 }
    Key L
    Check 'and shorter again' (Wait-For { $w.Client().bottom -eq (Px 220) }) $w.Client().bottom
    Key N
    Check 'a file without tags' (Wait-For { Plays '03 untitled recording.flac' }) $w.Title()
    $null = Wait-For { (Position) -gt 0.5 }
    Shot 'music-no-cover'
    Key N
    Check 'a damaged file shows a message' (Wait-For { Told }) $w.Title()
    Key Tab
    Key Tab
    Check 'Tab passes over what a damaged file cannot do' ($w.Query(8, 0) -ne 5 -and $w.Query(8, 0) -ne 11) ($w.Query(8, 0))
    Key Escape
    Shot 'damaged'
    Key P
    Check 'previous still works there' (Wait-For { Plays '03 untitled recording.flac' }) $w.Title()

    $w.Drop(@("$songs\02 Quiet Harbour.flac", "$songs\01 Rainy Terrace.flac"))
    Check 'several dropped files are the list, in order' (Wait-For { (Count) -eq 2 -and (Current) -eq 0 -and (Title-Is '01 Rainy Terrace.flac') }) "$(Count) $($w.Title())"
    Check 'music goes on with the next file' (Wait-For { (Current) -eq 1 } 9) (Current)
    $cut = Join-Path $root 'media\drive\Cut'
    $w.Drop(@("$cut\01 cut short.mka", "$cut\02 next.flac"))
    Check 'a cut track says that it ends early' (Wait-For { (Ended) -and (Told) } 12) "$(Ended) $(Told)"
    Start-Sleep -Seconds 1
    Check 'and stays, with its message' ((Current) -eq 0 -and (Message)) (Current)

    $w.Drop(@($trips))
    Check 'a dropped folder opens its files' (Wait-For { (Count) -eq 4 -and (Plays $walk) } 8) "$(Count) $($w.Title())"
    Key L
    foreach ($step in 1..12) {
        if ($w.Query(8, 0) -eq 15) { break }
        Key Tab
    }
    Key Down
    Key Down
    Key Down
    $w.Drop(@("$songs\02 Quiet Harbour.flac", "$songs\01 Rainy Terrace.flac"))
    $null = Wait-For { (Count) -eq 2 -and (Running) }
    Key Return
    Start-Sleep -Milliseconds 300
    Check 'a row that was focused in another list is not chosen' ((Current) -lt 2) (Current)

    $empty = Join-Path $root 'target\drive-empty'
    New-Item -ItemType Directory -Force $empty | Out-Null
    $w.Drop(@($empty))
    Check 'a folder without files says so' (Wait-For { Labelled } 3)
    Shot 'notice'
    Remove-Item $empty
    Check 'the focus was never taken' (-not $w.HasFocus())
}
finally {
    $w.Dispose()
}

Write-Host 'A bare name in another case'
$before = [Environment]::CurrentDirectory
[Environment]::CurrentDirectory = $trips
$w = Start-Feather '"HILL WALK 2.MP4"'
[Environment]::CurrentDirectory = $before
try {
    Check 'finds its folder, and is listed once' (Wait-For { (Count) -eq 4 -and (Current) -eq 1 }) "$(Count), $(Current)"
}
finally {
    $w.Dispose()
}

Write-Host 'A file without a length'
$w = Start-Feather "`"$root\media\drive\Odd\no length.mkv`""
try {
    $null = Wait-For { Plays 'no length.mkv' } 8
    Check 'has no length' ($w.Query(10, 0) -eq 0) $w.Query(10, 0)
    $null = Wait-For { (Position) -gt 1 }
    $at = Position
    Click-Part Seek 0.8
    Start-Sleep -Milliseconds 500
    Check 'a click on its bar does nothing' ((Position) -ge $at -and (Position) -lt $at + 2) (Position)
    Key Tab
    Check 'and Tab passes over it' ($w.Query(8, 0) -eq 5) ($w.Query(8, 0))
}
finally {
    $w.Dispose()
}

Write-Host 'A file that cannot jump'
$name = "feather-drive-$PID.mkv"
[PipeFile]::Serve($name, "$trips\$walk")
$w = Start-Feather "\\.\pipe\$name"
try {
    $null = Wait-For { (Running) -and (Seen) -gt 1 } 8
    $at = Position
    Key Right
    Check 'says so' (Wait-For { (Told) -and (Message) } 8)
    Check 'and plays on where it was' (Wait-For { (Running) -and (Seen) -ge $at - 0.5 -and (Seen) -lt $at + 3 } 8) "$at, $(Seen)"
    Shot 'cannot-jump'
}
finally {
    $w.Dispose()
}

Write-Host 'Subtitles beside and inside a film (AC6)'
$name = 'Evening ferry.mkv'
$w = Start-Feather "`"$film`""
try {
    Check 'a file beside the video is on at the start' (Wait-For { (Plays $name) -and (Subtitle) -match '^Deutsch \d$' } 8) (Subtitle)
    Hide-Controls
    $low = Drawn-Box 0
    $picture = Drawn-Box 1
    $off = [math]::Abs(($low.x + $low.width / 2) - ($picture.x + $picture.width / 2))
    Check 'the subtitle is centred low on the picture' ($off -le 3 -and $low.y -gt $picture.y + $picture.height * 0.6 -and $low.y + $low.height -le $picture.y + $picture.height -and $low.width -le $picture.width * 0.8 + 1) "$low on $picture"
    Shot 'subtitles-only'
    Show-Controls
    $bar = Get-Part Seek
    Check 'it lies above the controls while they show' (Wait-For { (Drawn-Box 0).y + (Drawn-Box 0).height -le $bar.y }) "$(Drawn-Box 0), $bar"
    Shot 'subtitles-controls'
    Hide-Controls
    Check 'and comes down again' (Wait-For { (Drawn-Box 0).y -eq $low.y }) "$(Drawn-Box 0), $low"

    Key T
    Check 'T opens the menu of sound and subtitles' (Wait-For { (MenuOpen) -and (Menu-Text) -match 'Open a file' }) (Menu-Text)
    $expected = @('Sound', 'English *', 'German, Commentary', 'Subtitles', 'Off', 'English', 'German, Signs',
        'French', 'Japanese (not supported)', 'German *', "Open a file$([char] 0x2026)")
    Check 'it names each track, and marks what is on' (((Menu-Lines) -join '|') -eq ($expected -join '|')) ((Menu-Lines) -join '|')
    Shot 'tracks-menu'
    $item = Get-Part 109
    Click ($item.x + 20) ($item.y + $item.height / 2)
    Start-Sleep -Milliseconds 300
    Check 'a track that is not supported cannot be chosen' ((MenuOpen) -and (Subtitle) -match '^Deutsch') (Subtitle)
    Key Escape
    Check 'Esc closes the menu' (-not (MenuOpen))

    Choose 'English' -Subtitle
    Check 'choosing a subtitle track shows it' (Wait-For { (Subtitle) -match '^English \d' } 3) (Subtitle)
    Check 'and closes the menu' (-not (MenuOpen))

    Write-Host 'Offset'
    Key Space
    Key Home
    $null = Wait-For { Seen-Between 0 1 }
    Key Right
    Key Right
    Check 'paused at 10 s the second cue shows' (Wait-For { (Seen-Between 9.9 10.2) -and (Subtitle) -eq 'English 2' }) "$(Position) $(Subtitle)"
    Key H
    Check 'H shows them 0.1 s later' (Wait-For { (Subtitle) -match '^English 1\n' }) (Subtitle)
    Check 'and says so' (Wait-For { (Label-Text) -eq 'Subtitles +0.1 s' }) (Label-Text)
    Key H
    Key H
    Check 'three times are 0.3 s' (Wait-For { (Label-Text) -eq 'Subtitles +0.3 s' }) (Label-Text)
    Key G
    Key G
    Key G
    Key G
    Check 'G shows them earlier' (Wait-For { (Label-Text) -eq 'Subtitles -0.1 s' -and (Subtitle) -eq 'English 2' }) "$(Label-Text) $(Subtitle)"
    Key H
    Key H
    # What a driver that was reset makes the window do.
    $w.Post(0x8000, 0, 0)
    $null = Wait-For { (Subtitle) -match '^English' } 8
    Key H
    Check 'a reset of the graphics driver keeps the shift' (Wait-For { (Label-Text) -eq 'Subtitles +0.2 s' }) (Label-Text)
    Key G
    Key G
    Key Space

    Write-Host 'Keys for the tracks'
    Hide-Controls
    Key S
    Check 'S takes the next track, drawn text without drawings' (Wait-For { (Subtitle) -match '^Signs \d$' }) (Subtitle)
    Check 'and names it' (Wait-For { (Label-Text) -eq 'Subtitles: German, Signs' }) (Label-Text)
    Key S
    Check 'then WebVTT' (Wait-For { (Subtitle) -match '^French \d$' }) (Subtitle)
    Key S
    Check 'then it passes over the picture track to the file beside' (Wait-For { (Subtitle) -match '^Deutsch \d$' }) (Subtitle)
    Key S
    Check 'then none' (Wait-For { (Label-Text) -eq 'Subtitles off' -and (Subtitle) -eq '' }) "$(Label-Text) $(Subtitle)"
    Key S
    Check 'and round to the first' (Wait-For { (Subtitle) -match '^English \d' }) (Subtitle)
    $at = Position
    $watch = [Diagnostics.Stopwatch]::StartNew()
    Key A
    Check 'A takes the next sound track and names it' (Wait-For { (Label-Text) -eq 'Sound: German, Commentary' }) (Label-Text)
    $moved = Wait-For { (Running) -and (Position) -gt $at + 0.2 } 3
    $lost = $watch.Elapsed.TotalSeconds - ((Position) - $at)
    Check 'playing goes on at the same place, with a break of less than a second' ($moved -and $lost -lt 1 -and (Position) -lt $at + 3) "$at, $(Position), $lost s lost"
    Key T
    Check 'the menu marks the new sound' (Wait-For { (Menu-Lines) -contains 'German, Commentary *' }) (Menu-Text)
    Key Escape

    Write-Host 'The right click menu has the tracks'
    $middle = Center
    Right-Click $middle.x $middle.y
    # Open, Play, Previous, Next, Speed, Sound, Subtitles: the last one opens on Off.
    Menu-Keys @('Down', 'Down', 'Down', 'Down', 'Down', 'Down', 'Down', 'Right', 'Return')
    Check 'its Subtitles submenu turns them off' (Wait-For { $w.Find('#32768') -eq [IntPtr]::Zero -and (Subtitle) -eq '' }) (Subtitle)

    Write-Host 'Subtitle files'
    $w.Drop(@($words))
    Check 'a dropped subtitle file is shown with the film' (Wait-For { (Subtitle) -match '^Extra \d$' }) (Subtitle)
    Check 'and the film plays on' ((Plays $name) -and (Position) -gt $at)
    Choose 'Off' -Subtitle
    Check 'Off takes it away' (Wait-For { (Subtitle) -eq '' })
    Choose "Open a file$([char] 0x2026)" -Subtitle -Posted
    Check 'Open a file asks for one' (Wait-For { $w.Find('#32770') -ne [IntPtr]::Zero })
    $dialog = $w.Find('#32770')
    [Feather]::SetText([Feather]::FileNameBox($dialog), $words)
    $w.PostTo($dialog, 0x0111, 1, 0)
    Check 'and shows it' (Wait-For { (Subtitle) -match '^Extra \d$' } 8) (Subtitle)
    if ($w.Find('#32770') -ne [IntPtr]::Zero) { $w.PostTo($w.Find('#32770'), 0x0010, 0, 0) }

    Write-Host 'The tracks menu in the smallest window'
    $w.Resize((Px 360), (Px 200))
    Start-Sleep -Milliseconds 300
    Show-Controls
    Click-Part Tracks
    Check 'it opens' (Wait-For { (MenuOpen) -and (Menu-Text) -ne '' }) (Menu-Text)
    $first = Menu-Text
    $shown = @(100..111 | Where-Object { Get-Part $_ })
    $outside = @($shown | Where-Object { $item = Get-Part $_; (Hit ($item.x + 20) ($item.y + $item.height / 2)) -ne 1 -or $item.y -lt (Px 32) })
    Check 'every row in view can be clicked, below the title bar' ($shown.Count -gt 0 -and $outside.Count -eq 0) "$shown, not $outside"
    Shot 'narrow-tracks-menu'
    $item = Get-Part $shown[0]
    $screen = $w.ToScreen($item.x + 20, $item.y + 3)
    foreach ($notch in 1..8) { $null = $w.Send(0x020A, (-120 -shl 16), (At $screen.x $screen.y)) }
    Check 'the wheel scrolls it to its last row' (Wait-For { (Menu-Lines)[-1] -match '^Open a file' -and (Menu-Text) -ne $first }) (Menu-Text)
    Key Escape
    $w.Resize((Px 900), (Px 520))

    Write-Host 'What was chosen for a film is remembered'
    Choose 'French' -Subtitle
    $null = Wait-For { (Subtitle) -match '^French' }
    Close-Feather
    $w = Start-Feather "`"$film`"" -Keep
    Check 'the subtitle track is the same' (Wait-For { (Plays $name) -and (Subtitle) -match '^French \d$' } 8) (Subtitle)
    Key T
    Check 'and the sound track' (Wait-For { (Menu-Lines) -contains 'German, Commentary *' }) (Menu-Text)
    Key Escape
    Check 'a short film starts at its start' ((Position) -lt 5) (Position)
    Key H
    Check 'and its subtitles are not moved' (Wait-For { (Label-Text) -eq 'Subtitles +0.1 s' }) (Label-Text)
    $w.Drop(@($words))
    $null = Wait-For { (Subtitle) -match '^Extra' }
    Close-Feather
    $w = Start-Feather "`"$film`"" -Keep
    Check 'a subtitle file from another folder is remembered too' (Wait-For { (Subtitle) -match '^Extra \d$' } 8) (Subtitle)
    Check 'the focus was never taken' (-not $w.HasFocus())
}
finally {
    $w.Dispose()
}

Write-Host 'Position, volume and window are remembered'
$w = Start-Feather "`"$long`""
try {
    $null = Wait-For { Plays 'Long crossing.mkv' } 8
    Key Down
    Key M
    Click-Part Seek 0.25
    $null = Wait-For { Seen-Between 90 120 }
    Key Space
    # As when the user drags an edge.
    $w.Sizing()
    $w.Resize((Px 700), (Px 420))
    Start-Sleep -Milliseconds 300
    $at = Position
    $size = $w.Client()
    $corner = $w.ToScreen(0, 0)
    Close-Feather
    $w = Start-Feather "`"$long`"" -Keep -InPlace
    $client = $w.Client()
    $now = $w.ToScreen(0, 0)
    Step-Aside $w
    Check 'it goes on where it stopped, and says so' (Wait-For { (Label-Text) -match '^Resumed at 0[12]:\d\d  Home: from start$' } 8) (Label-Text)
    Shot 'resumed'
    Check 'at that place' (Wait-For { (Running) -and (Position) -ge $at - 1 -and (Position) -lt $at + 6 } 8) "$at, $(Position)"
    Check 'volume and mute are as they were' ((Volume) -eq 95 -and (Muted)) "$(Volume), $(Muted)"
    Check 'the window has the size that the user gave it' ($client.right -eq $size.right -and $client.bottom -eq $size.bottom) "$($client.right)x$($client.bottom), not $($size.right)x$($size.bottom)"
    Check 'and its place' ([math]::Abs($now.x - $corner.x) -le 1 -and [math]::Abs($now.y - $corner.y) -le 1) "$($now.x), $($now.y), not $($corner.x), $($corner.y)"
    Check 'the speed is normal' ((Speed) -eq 100) (Speed)
    Check 'the label goes after a few seconds' (Wait-For { -not (Labelled) } 6)
    Key Home
    Check 'Home goes to the start' (Wait-For { Seen-Between 0 3 }) (Seen)
    Click-Part Seek 0.97
    $null = Wait-For { Seen-Between 395 420 }
    Close-Feather
    $w = Start-Feather "`"$long`"" -Keep
    $null = Wait-For { (Plays 'Long crossing.mkv') -and (Position) -gt 1 } 8
    Check 'a place near the end is forgotten' ((Position) -lt 6 -and (Label-Text) -notmatch 'Resumed') "$(Position) $(Label-Text)"
}
finally {
    $w.Dispose()
}

# A window that the user did not size is small again, without a file.
$w = Start-Feather ''
try {
    $w.Resize((Px 700), (Px 420))
    Close-Feather
    $w = Start-Feather '' -Keep
    $client = $w.Client()
    Check 'a size that the user did not give is not remembered' ($client.right -eq (Px 576) -and $client.bottom -eq (Px 220)) "$($client.right)x$($client.bottom)"
}
finally {
    $w.Dispose()
}

Write-Host 'Recent files'
$gone = Join-Path $root 'target\drive-gone'
New-Item -ItemType Directory -Force $gone | Out-Null
Copy-Item "$trips\Hill walk 2.mp4" "$gone\Gone soon.mp4"
$w = Start-Feather "`"$long`""
try {
    $null = Wait-For { Plays 'Long crossing.mkv' } 8
    Click-Part Seek 0.25
    $null = Wait-For { Seen-Between 90 120 }
    Close-Feather
    foreach ($file in @($film, "$gone\Gone soon.mp4", "$songs\02 Quiet Harbour.flac")) {
        $w = Start-Feather "`"$file`"" -Keep
        $null = Wait-For { (Running) -and (Position) -gt 0.3 } 8
        Close-Feather
    }
    Remove-Item "$gone\Gone soon.mp4"
    $w = Start-Feather '' -Keep
    $null = Wait-For { (Recent-Text) -ne '' }
    $lines = @((Recent-Text) -split "`n")
    $wanted = '^02 Quiet Harbour\.flac\|04:07~Gone soon\.mp4\|00:20~Evening ferry\.mkv\|01:30~Long crossing\.mkv\|0[12]:\d\d of 07:00$'
    Check 'the empty window lists the newest files, with their times' (($lines -join '~') -match $wanted) ($lines -join '~')
    Shot 'recent'
    Key Tab
    Key Tab
    Check 'Tab goes on to the files' ($w.Query(8, 0) -eq 1000) ($w.Query(8, 0))
    Key Down
    Check 'and Down to the next' ($w.Query(8, 0) -eq 1001) ($w.Query(8, 0))
    Key Return
    Check 'Enter on a file that is gone says so' (Wait-For { (Told) -and (Message) } 8)
    Close-Feather
    $w = Start-Feather '' -Keep
    $null = Wait-For { (Recent-Text) -ne '' }
    Check 'and its row has gone' ((Recent-Text) -notmatch 'Gone soon' -and (Recent-Text) -match 'Quiet Harbour') (Recent-Text)
    $row = Get-Part 1001
    Click ($row.x + 20) ($row.y + $row.height / 2)
    Check 'a click opens the file' (Wait-For { Plays $name } 8) $w.Title()
    Close-Feather
    $w = Start-Feather '' -Keep
    $null = Wait-For { (Recent-Text) -match '^Evening ferry' }
    $row = Get-Part 1002
    Right-Click ($row.x + 20) ($row.y + $row.height / 2)
    Menu-Keys @('Down', 'Return')
    Check 'Remove from the list takes one file' (Wait-For { (Recent-Text) -notmatch 'Long crossing' -and (Recent-Text) -match 'Quiet Harbour' }) (Recent-Text)
    $row = Get-Part 1000
    Right-Click ($row.x + 20) ($row.y + $row.height / 2)
    Menu-Keys @('Down', 'Down', 'Return')
    Check 'Clear the list takes all' (Wait-For { (Recent-Text) -eq '' -and -not (Get-Part 1000) }) (Recent-Text)
    Close-Feather
    $w = Start-Feather '' -Keep
    Start-Sleep -Milliseconds 300
    Check 'and they stay gone' (-not (Get-Part 1000) -and (Recent-Text) -eq '') (Recent-Text)
}
finally {
    $w.Dispose()
    Remove-Item $gone -Recurse -Force
}

Write-Host 'Two windows, and a damaged memory'
$w = Start-Feather "`"$film`""
try {
    $null = Wait-For { Plays $name } 8
    $other = Start-Feather "`"$long`"" -Keep
    try {
        $first = $w
        $w = $other
        $null = Wait-For { Plays 'Long crossing.mkv' } 8
        Close-Feather
        $w = $first
        Close-Feather
    }
    finally {
        $other.Dispose()
    }
    $w = Start-Feather '' -Keep
    $null = Wait-For { (Recent-Text) -ne '' }
    Check 'two windows keep the files of both' ((Recent-Text) -match 'Evening ferry' -and (Recent-Text) -match 'Long crossing') (Recent-Text)
    Close-Feather
    [IO.File]::WriteAllBytes($remembered, [byte[]] (1..4096 | ForEach-Object { 255 }))
    $w = Start-Feather '' -Keep
    Start-Sleep -Milliseconds 500
    Check 'a damaged memory is a fresh start, without a message' ((Kind) -eq 'empty' -and -not (Message) -and (Recent-Text) -eq '') "$(Kind) $(Recent-Text)"
}
finally {
    $w.Dispose()
}

Write-Host 'Turned pictures'
foreach ($turn in 90, 180, 270) {
    $w = Start-Feather "`"$root\media\turn_$turn.mp4`""
    try {
        $null = Wait-For { (Plays "turn_$turn.mp4") -and (Position) -gt 0.5 } 8
        Key Space
        Start-Sleep -Milliseconds 300
        $box = Drawn-Box 1
        $middle = $box.x + $box.width / 2
        $half = $box.y + $box.height / 2
        $top, $bottom, $left, $right = Colours @(@($middle, ($box.y + $box.height * 0.11)), @($middle, ($box.y + $box.height * 0.7)),
            @(($box.x + $box.width * 0.1), $half), @(($box.x + $box.width * 0.9), $half))
        $red = @(@($top, $bottom, $left, $right) | ForEach-Object { $_.R -gt $_.B })
        Check "turned by $turn it stands upright" (($red -join ' ') -eq 'True False False False') ($red -join ' ')
        $portrait = $turn -ne 180
        Check "turned by $turn the picture has its shape" (($box.height -gt $box.width) -eq $portrait) "$($box.width)x$($box.height)"
        if ($turn -eq 90) { Shot 'video-turned' }
    }
    finally {
        $w.Dispose()
    }
}

Write-Host 'Interlaced'
$w = Start-Feather "`"$root\media\interlaced.mkv`""
try {
    Check 'the interlaced file plays' (Wait-For { (Plays 'interlaced.mkv') -and (Position) -gt 0.5 } 8)
    Hide-Controls
    $box = Drawn-Box 1
    # The lines that are compared reach 100 below the middle.
    Check 'and has a picture' ($box.width -gt 0 -and $box.height -ge 200) "$box"
    $x = $box.x + $box.width / 2
    $column = @(Colours @(0..99 | ForEach-Object { , @($x, ($box.y + $box.height / 2 + $_)) }))
    # The fields are grays from 30 to 210: black is no picture at all.
    $levels = $column | ForEach-Object R | Measure-Object -Minimum -Maximum
    Check 'as bright as its fields' ($levels.Minimum -ge 20 -and $levels.Maximum -le 230) "from $($levels.Minimum) to $($levels.Maximum)"
    $step = (1..99 | ForEach-Object { [math]::Abs($column[$_].R - $column[$_ - 1].R) } | Measure-Object -Maximum).Maximum
    Check 'the two fields are not woven into stripes' ($step -lt 20) "neighbouring lines differ by $step"
}
finally {
    $w.Dispose()
}

Write-Host 'Music and video by turns'
$turns = Join-Path $root 'target\drive-turns'
New-Item -ItemType Directory -Force $turns | Out-Null
Copy-Item "$trips\Hill walk 1.mkv" "$turns\Named like music.mka"
Copy-Item "$songs\02 Quiet Harbour.flac" "$turns\Named like a film.mkv"
$w = Start-Feather "`"$trips\Hill walk 1.mkv`""
$null = Wait-For { Plays 'Hill walk 1.mkv' } 8
$usual = $w.Client()
$w.Dispose()
$w = Start-Feather "`"$turns\Named like music.mka`""
try {
    Check 'a film with the name of music shows its picture' (Wait-For { (Plays 'Named like music.mka') -and (Kind) -eq 'video' } 8) "$(Kind) $(Seen)"
    $client = $w.Client()
    Check 'and sizes the window as a film does' ($client.right -eq $usual.right -and $client.bottom -eq $usual.bottom) "$($client.right)x$($client.bottom)"
    foreach ($turn in 1..3) {
        $w.Drop(@("$songs\02 Quiet Harbour.flac"))
        Check "a song after a film, $turn" (Wait-For { (Plays '02 Quiet Harbour.flac') -and (Kind) -eq 'music' } 8) "$($w.Title()) $(Kind)"
        $w.Drop(@("$trips\Hill walk 1.mkv"))
        Check "a film after a song, $turn" (Wait-For { (Plays 'Hill walk 1.mkv') -and (Kind) -eq 'video' } 8) "$($w.Title()) $(Kind)"
    }
    # The keys come before the file is open, and so before the graphics card is asked for.
    $w.Drop(@("$turns\Named like music.mka"))
    foreach ($press in 1..4) { $w.Post(0x0100, $keys['Right'], 0) }
    $null = Wait-For { (Plays 'Named like music.mka') -and (Kind) -eq 'video' } 8
    Check 'a jump while such a film opens is kept' ((Position) -ge 20 -and (Position) -lt 30) (Position)
    $w.Drop(@("$turns\Named like a film.mkv"))
    Check 'a song with the name of a film plays as music' (Wait-For { (Plays 'Named like a film.mkv') -and (Kind) -eq 'music' } 8) "$($w.Title()) $(Kind)"
    $at = Position
    Check 'and goes on' (Wait-For { (Running) -and (Position) -gt $at + 1 } 4) (Position)
    Shot 'music-named-film'
    Close-Feather
}
finally {
    $w.Dispose()
}
Remove-Item $turns -Recurse -Force

Write-Host 'Sound and picture while the controls fade and the list scrolls (AC2)'
foreach ($run in @(@('sync_1080p.mkv', ''), @('sync_4k10.mkv', ''), @('sync_1080p.mkv', ' --speed 1.5'),
        @('sync_4k10.mkv', ' --speed 2'))) {
    $file, $extra = $run
    $log = Join-Path $root "target\drive-$file$($extra -replace '[ -]', '').txt"
    $w = Start-Feather "--self-test `"$root\media\$file`" --seconds 30 --seeks 20$extra" $log
    try {
        $null = Wait-For { @(Get-Content $log) -match '^open ' } 25
        # Low enough that the files of the folder do not all fit.
        $w.Resize($w.Client().right, (Px 420))
        Key L
        $turns = 0
        # What was seen on the screen: controls that came and went again, a list that moved both ways.
        $fades = 0
        $visible = $false
        $down = $false
        $up = $false
        while (-not $w.HasExited() -and $turns -lt 40) {
            # A mouse move brings the controls, and 2 s later they fade away again.
            $client = $w.Client()
            $x = [int]($client.right / 4) + 2 * ($turns % 20)
            try {
                if ($visible -and (Alpha) -eq 0) { $fades++; $visible = $false }
                if ($turns -eq 1) {
                    # Nothing may change the file or the speed of a test.
                    $at = Current
                    $speed = Speed
                    Key N
                    Send-Char ']'
                    Check "$file$extra ignores another file and speed" ((Current) -eq $at -and (Speed) -eq $speed) "$(Current), $(Speed)"
                }
                $list = Get-Part List
                if ($list) {
                    $screen = $w.ToScreen($list.x + 20, $list.y + (Px 45))
                    $direction = if ($turns % 4 -lt 2) { -120 } else { 120 }
                    $from = $w.Query(19, 0)
                    foreach ($notch in 1..8) {
                        $null = $w.Send(0x020A, ($direction -shl 16), (At $screen.x $screen.y))
                        Start-Sleep -Milliseconds 60
                        $down = $down -or $w.Query(19, 0) -gt $from
                        $up = $up -or $w.Query(19, 0) -lt $from
                    }
                }
                # Off the list, where a resting mouse would keep the controls.
                Move-Mouse $x ([int]($client.bottom / 2))
                Start-Sleep -Milliseconds 400
                $visible = $visible -or (Alpha) -eq 100
            }
            catch {
                # The test ends by itself, also between two messages.
                if ($w.ExitCode(5000) -eq -1) { throw }
            }
            $turns++
            Start-Sleep -Milliseconds 2400
        }
        $code = $w.ExitCode(20000)
        $summary = @(@(Get-Content $log) -match '^summary ')
        Write-Host "  $file$extra`: $summary"
        Check "$file$extra had the controls fading and the list scrolling" ($fades -ge 2 -and $down -and $up) "$fades, $down, $up"
        Check "$file$extra stays within 40 ms" ($code -eq 0 -and $summary.Count -eq 1 -and $summary[0] -match 'result=pass') "exit $code"
    }
    finally {
        $w.Dispose()
    }
}

Write-Host 'The user''s own memory'
Check 'was not touched' ((Own-Time) -eq $ownBefore) "$ownBefore, $(Own-Time)"
Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue

Write-Host "$($script:checks - $script:failures.Count) of $script:checks checks passed"
if ($script:failures.Count -gt 0) {
    $script:failures | ForEach-Object { Write-Host "FAILED: $_" }
    exit 1
}
