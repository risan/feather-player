# What drive.ps1, update.ps1 and measure.ps1 share: they start Feather, send messages to its window and ask
# it what it shows. A script sets $feather, $data (where Feather remembers) and $Shots (where pictures go,
# or nothing) and then runs this file in its own scope. The functions act on the window in $w.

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

    [StructLayout(LayoutKind.Sequential)]
    struct Counters {
        public uint cb, pageFaults;
        public UIntPtr peakWorkingSet, workingSet, peakPaged, paged, peakNonPaged, nonPaged,
            pagefile, peakPagefile, privateUsage, privateWorkingSet;
        public ulong sharedCommit;
    }
    [DllImport("kernel32.dll", EntryPoint = "K32GetProcessMemoryInfo", SetLastError = true)]
    static extern bool GetProcessMemoryInfo(IntPtr process, ref Counters counters, uint size);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern IntPtr OpenProcess(uint access, bool inherit, int id);

    ProcessInfo info;
    FileStream output;
    public IntPtr Window;
    // From the start of the program until its window was visible.
    public double StartMilliseconds;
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
        while ((Window = Find("FeatherPlayer")) == IntPtr.Zero) {
            if (watch.ElapsedMilliseconds > 10000) { Dispose(); throw new Exception("no window"); }
            Thread.Sleep(1);
        }
        StartMilliseconds = watch.Elapsed.TotalMilliseconds;
    }

    // A player that another one has started. Its window must be there.
    public Feather(int id) {
        info.processId = id;
        Window = Find("FeatherPlayer");
        if (Window == IntPtr.Zero) { throw new Exception("no window"); }
        info.process = OpenProcess(0x1FFFFF, false, id);
        if (info.process == IntPtr.Zero) { throw new Win32Exception(); }
    }

    public double PrivateMegabytes() {
        var counters = new Counters();
        counters.cb = (uint)Marshal.SizeOf(typeof(Counters));
        if (!GetProcessMemoryInfo(info.process, ref counters, counters.cb)) { throw new Win32Exception(); }
        if (HasExited()) { throw new Exception("the player has exited"); }
        return counters.privateWorkingSet.ToUInt64() / 1048576.0;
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

    // Words that the latest present drew, one UTF-16 unit for each question.
    public string Drawn(int which) {
        var text = new StringBuilder();
        for (int at = 0; at < 2000; at++) {
            long unit = Query(21, (long)which << 16 | (uint)at);
            if (unit < 0) { break; }
            text.Append((char)unit);
        }
        return text.ToString().TrimEnd('\n');
    }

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
    public Bitmap Picture() {
        var rect = Client();
        var bitmap = new Bitmap(rect.right, rect.bottom);
        using (var graphics = Graphics.FromImage(bitmap)) {
            var dc = graphics.GetHdc();
            bool done = PrintWindow(Window, dc, 3);
            graphics.ReleaseHdc(dc);
            if (!done) { throw new Exception("PrintWindow failed"); }
        }
        return bitmap;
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
        Start-Sleep -Milliseconds 20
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
function OnTop { Flag 2048 }
function Repeat { @('off', 'file', 'folder')[($w.Query(2, 0) -shr 12) -band 3] }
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
# The parts, by their numbers in $parts, that show a tooltip and have the keyboard focus. 0 is none.
function Tip { $w.Query(17, 0) }
function Focus { $w.Query(8, 0) }
function Told { [bool]$w.Query(18, 0) }
# How far the latest present had scrolled the list.
function Scrolled { $w.Query(19, 0) }
function Running { [bool]$w.Query(20, 0) }
function Seen-Between([double] $from, [double] $to) { $at = Seen; $at -ge $from -and $at -lt $to }
# The named file is the one that plays: its sound or picture moves, and a video shows its picture.
function Plays([string] $name) {
    (Title-Is $name) -and (Running) -and ((Kind) -ne 'video' -or (Seen) -ge 0)
}
function Menu-Up { $w.Find('#32768') -ne [IntPtr]::Zero }
function Dialog-Up { $w.Find('#32770') -ne [IntPtr]::Zero }
# Pixels for a length in the design's units.
function Px([double] $units) { [int][math]::Round($units * $w.Scale) }

$parts = @{ Minimize = 1; Maximize = 2; Close = 3; Seek = 4; Play = 5; Previous = 6; Next = 7; Mute = 8
    Volume = 9; Time = 10; Speed = 11; Files = 12; FullScreen = 13; Open = 14; List = 15; Tracks = 16
    Update = 17
}
$keys = @{ Space = 0x20; Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Home = 0x24; Escape = 0x1B
    Return = 0x0D; Tab = 0x09; Back = 0x08; PageUp = 0x21; PageDown = 0x22; F11 = 0x7A
    K = 0x4B; M = 0x4D; F = 0x46; N = 0x4E; P = 0x50; L = 0x4C; O = 0x4F; T = 0x54; S = 0x53; A = 0x41
    G = 0x47; H = 0x48; End = 0x23; F1 = 0x70; W = 0x57; Digit7 = 0x37; R = 0x52
}

# A rectangle that Feather answers as x, y, width and height of 16 bits each.
function Unpack([long] $packed) {
    [pscustomobject]@{
        x = $packed -band 0xffff; y = ($packed -shr 16) -band 0xffff
        width = ($packed -shr 32) -band 0xffff; height = ($packed -shr 48) -band 0xffff
    }
}
function Get-Part($name) {
    $code = if ($name -is [int]) { $name } else { $parts[$name] }
    $packed = $w.Query(7, $code)
    if ($packed -ne 0) { Unpack $packed }
}
# Where the latest present drew the subtitle (0) or the picture (1).
function Drawn-Box([int] $which) { Unpack $w.Query(22, $which) }
function At([int] $x, [int] $y) { return (($y -band 0xffff) -shl 16) -bor ($x -band 0xffff) }
function Move-Mouse([int] $x, [int] $y, [int] $held = 0) { $null = $w.Send(0x0200, $held, (At $x $y)) }
function Press-Mouse([int] $x, [int] $y) { $null = $w.Send(0x0201, 1, (At $x $y)) }
function Release-Mouse([int] $x, [int] $y) { $null = $w.Send(0x0202, 0, (At $x $y)) }
function Click([int] $x, [int] $y) { Move-Mouse $x $y; Press-Mouse $x $y; Release-Mouse $x $y }
function Double-Click([int] $x, [int] $y) {
    Click $x $y
    $null = $w.Send(0x0203, 1, (At $x $y))
    Release-Mouse $x $y
}
# Turns the wheel over a point, by notches up or, below zero, down.
function Turn-Wheel([int] $x, [int] $y, [int] $notches) {
    $screen = $w.ToScreen($x, $y)
    $null = $w.Send(0x020A, ((120 * $notches) -shl 16), (At $screen.x $screen.y))
}
# Clicks without waiting: a dialog runs inside the handling of the click that opens it.
function Post-Click([int] $x, [int] $y) {
    $w.Post(0x0201, 1, (At $x $y))
    $w.Post(0x0202, 0, (At $x $y))
}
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
function Tab-To([string] $name) {
    foreach ($step in 1..12) {
        if ((Focus) -eq $parts[$name]) { return }
        Key Tab
    }
}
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
        $picture = $w.Picture()
        $picture.Save((Join-Path $Shots "$name.png"))
        $picture.Dispose()
    }
}
# The real pointer would act on the controls or keep them there, so the window moves away from it. It
# can also have grown under it since it opened.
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
# Runs the actions on the window of a new Feather, and ends whichever window they leave in $w.
function With-Feather([string] $title, [string] $arguments, [scriptblock] $actions) {
    Write-Host $title
    $w = Start-Feather $arguments
    try {
        . $actions
    }
    finally {
        $w.Dispose()
    }
}
function Title-Is([string] $name) { $w.Title() -eq "$name - Feather Player" }
# What the latest present drew, and not what was asked for.
function Subtitle { $w.Drawn(0) }
function Menu-Text { $w.Drawn(1) }
function Recent-Text { $w.Drawn(2) }
function Label-Text { $w.Drawn(3) }
function Update-Text { $w.Drawn(4) }
function Keys-Text { $w.Drawn(5) }
function Tip-Text { $w.Drawn(6) }
function Menu-Lines { @((Menu-Text) -split "`n") }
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
    $x, $y = ($item.x + 20), ($item.y + $item.height / 2)
    if ($Posted) { Post-Click $x $y } else { Click $x $y }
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
function Hide-Controls { Step-Aside $w; $null = $w.Send(0x02A3, 0, 0); $null = Wait-For { (Alpha) -eq 0 } 6 }
function Right-Click([int] $x, [int] $y) {
    # The window can have grown under the real pointer, which would take the highlight of the menu.
    Step-Aside $w
    $w.Post(0x0204, 2, (At $x $y))
    $w.Post(0x0205, 0, (At $x $y))
    Check 'a right click opens a menu' (Wait-For { Menu-Up })
}
function Menu-Keys([string[]] $names) {
    foreach ($name in $names) { $w.Post(0x0100, $keys[$name], 0) }
}
# The colour of the window at these points, from its own picture.
function Colours($points) {
    $picture = $w.Picture()
    foreach ($point in $points) { $picture.GetPixel([int] $point[0], [int] $point[1]) }
    $picture.Dispose()
}
# The end of a script: the user's own memory must not have changed, and how many checks passed.
function Sum-Up {
    Write-Host 'The user''s own memory'
    Check 'was not touched' ((Own-Time) -eq $ownBefore) "$ownBefore, $(Own-Time)"
    Remove-Item $data -Recurse -Force -ErrorAction SilentlyContinue

    Write-Host "$($script:checks - $script:failures.Count) of $script:checks checks passed"
    if ($script:failures.Count -gt 0) {
        $script:failures | ForEach-Object { Write-Host "FAILED: $_" }
        exit 1
    }
}
