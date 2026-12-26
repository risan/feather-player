# Drives the release window with keyboard and mouse messages, and checks what happens (AC5).
# Needs a release build and the files of scripts/make-media.sh. Every message goes to Wren's own
# window: the real mouse is not moved, nothing is typed into other programs, and the window never
# takes the focus. All sound in these files is silent. Keep the mouse away from the window.
# With -Shots <folder>, pictures of the window are written there.
param([string] $Shots = '')
$ErrorActionPreference = 'Stop'

$root = Split-Path $PSScriptRoot
$wren = Join-Path $root 'target\release\wren.exe'
$trips = Join-Path $root 'media\drive\Trips'
$songs = Join-Path $root 'media\drive\Songs'

Add-Type -AssemblyName System.Drawing
Add-Type -ReferencedAssemblies System.Drawing -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.ComponentModel;
using System.Diagnostics;
using System.Drawing;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public sealed class Wren : IDisposable {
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
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr window, ref Point point);
    [DllImport("user32.dll")] static extern bool GetCursorPos(out Point point);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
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
    readonly uint query = RegisterWindowMessageW("Wren.Query");

    static Wren() { SetProcessDpiAwarenessContext((IntPtr)(-4)); }

    // Started without the focus, as a window that opens behind the user's work. Its output goes
    // to the file `log`, if one is given.
    public Wren(string program, string arguments, string log) {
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
        if (!CreateProcessW(program, command, IntPtr.Zero, IntPtr.Zero, logged, 0, IntPtr.Zero, null,
                ref startup, out info)) {
            throw new Win32Exception();
        }
        var watch = Stopwatch.StartNew();
        while ((Window = Find("Wren")) == IntPtr.Zero) {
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

    public bool HasExited() { return WaitForSingleObject(info.process, 0) == 0; }

    public int ExitCode(int milliseconds) {
        if (WaitForSingleObject(info.process, (uint)milliseconds) != 0) { return -1; }
        uint code;
        GetExitCodeProcess(info.process, out code);
        return (int)code;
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

$script:failures = @()
$script:checks = 0

function Check([string] $name, [bool] $passed, [string] $found = '') {
    $script:checks++
    if ($passed) {
        Write-Host "  ok    $name"
    }
    else {
        $script:failures += $name
        Write-Host "  FAIL  $name $found"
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
# Pixels for a length in the design's units.
function Px([double] $units) { [int][math]::Round($units * $w.Scale) }

$parts = @{ Minimize = 1; Maximize = 2; Close = 3; Seek = 4; Play = 5; Previous = 6; Next = 7; Mute = 8
    Volume = 9; Time = 10; Speed = 11; Files = 12; FullScreen = 13; Open = 14; List = 15
}
$keys = @{ Space = 0x20; Left = 0x25; Up = 0x26; Right = 0x27; Down = 0x28; Home = 0x24; Escape = 0x1B
    Return = 0x0D; Tab = 0x09; Back = 0x08; PageUp = 0x21; PageDown = 0x22; F11 = 0x7A
    K = 0x4B; M = 0x4D; F = 0x46; N = 0x4E; P = 0x50; L = 0x4C; O = 0x4F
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
    foreach ($place in @(@(40, 40), @(1800, 40), @(40, 900), @(1800, 900))) {
        if (-not $player.HasRealPointer()) { break }
        $player.MoveTo($place[0], $place[1])
    }
}
function Start-Wren([string] $arguments, [string] $log = '') {
    $player = [Wren]::new($wren, $arguments, $log)
    Step-Aside $player
    return $player
}
function Loaded([string] $module) {
    @(Get-Process -Id $w.Id | ForEach-Object Modules | Where-Object ModuleName -like "$module*").Count -gt 0
}
function Title-Is([string] $name) { $w.Title() -eq "$name - Wren" }

$walk = 'Hill walk 1.mkv'

Write-Host 'Command line, a video'
$w = Start-Wren "`"$trips\$walk`""
try {
    Check 'the video opens' (Wait-For { (Kind) -eq 'video' -and (Position) -gt 0.2 }) (Kind)
    Check 'the title names it' (Title-Is $walk) $w.Title()
    Check 'the folder is listed without the text file' (Wait-For { (Count) -eq 4 }) (Count)
    $client = $w.Client()
    Check 'the window takes the size of the picture' ($client.right -eq 1280 -and $client.bottom -eq 720) "$($client.right)x$($client.bottom)"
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
    Check 'a control shows its tooltip' (Wait-For { $w.Query(12, 0) -eq 12 } 2)
    Shot 'video-tooltip'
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

    Write-Host 'Seek'
    Key Home
    Check 'Home goes to the start' (Wait-For { (Position) -lt 1.5 }) (Position)
    Key Right
    Check 'Right goes 5 s on' (Wait-For { (Position) -ge 5 -and (Position) -lt 8 }) (Position)
    Key Left
    Check 'Left goes 5 s back' (Wait-For { (Position) -lt 4 }) (Position)
    Control-Key Right
    Check 'Ctrl Right goes 60 s on' (Wait-For { (Position) -ge 60 -and (Position) -lt 66 }) (Position)
    Control-Key Left
    Check 'Ctrl Left goes 60 s back' (Wait-For { (Position) -lt 8 }) (Position)
    Click-Part Seek 0.5
    Check 'a click on the bar jumps there' (Wait-For { (Position) -gt 57 -and (Position) -lt 64 }) (Position)
    $bar = Get-Part Seek
    $y = [int]($bar.y + $bar.height / 2)
    Move-Mouse ($bar.x + 200) $y
    Press-Mouse ($bar.x + 200) $y
    foreach ($step in 3..8) {
        Move-Mouse ([int]($bar.x + $bar.width * $step / 10)) $y 1
        Start-Sleep -Milliseconds 40
    }
    Check 'the picture follows the drag' (Wait-For { (Position) -gt 85 }) (Position)
    Move-Mouse ([int]($bar.x + $bar.width * 0.25)) $y 1
    Release-Mouse ([int]($bar.x + $bar.width * 0.25)) $y
    Check 'letting go jumps to that place' (Wait-For { (Position) -gt 26 -and (Position) -lt 33 }) (Position)
    Key Space
    Check 'a paused picture catches up with the seek' (Wait-For { [math]::Abs($w.Query(13, 0) / 1000 - (Position)) -lt 0.1 })
    $before = $w.Query(13, 0)
    Send-Char '.'
    Check 'a full stop shows the next picture' (Wait-For { $w.Query(13, 0) - $before -ge 25 -and $w.Query(13, 0) - $before -le 45 }) ($w.Query(13, 0) - $before)
    $before = $w.Query(13, 0)
    Send-Char ','
    Check 'a comma goes one picture back' (Wait-For { $before - $w.Query(13, 0) -ge 25 -and $before - $w.Query(13, 0) -le 45 }) ($before - $w.Query(13, 0))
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
    Key Down
    Key Down
    Check 'Down turns the volume down' ((Volume) -eq 90) (Volume)
    Key Up
    Check 'Up turns it up' ((Volume) -eq 95) (Volume)
    Key M
    Check 'M mutes' (Muted)
    Key M
    Check 'and ends it' (-not (Muted))
    Click-Part Mute
    Check 'the button mutes' (Muted)
    Click-Part Mute
    Click-Part Volume 0.3
    Check 'a click on the volume bar sets it' ((Volume) -gt 15 -and (Volume) -lt 40) (Volume)
    $at = Volume
    $screen = $w.ToScreen($middle.x, $middle.y)
    $null = $w.Send(0x020A, (120 -shl 16), (At $screen.x $screen.y))
    Check 'the wheel turns it by 5 %' ((Volume) -eq $at + 5) (Volume)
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
    $item = Get-Part 25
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
    Check 'F fills the screen' ((FullScreen) -and $w.Client().right -gt 1900) $w.Client().right
    Key Escape
    Check 'Esc leaves it' (-not (FullScreen))
    Key F11
    Check 'F11 fills the screen' (FullScreen)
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
    Check 'the maximize button offers snap layouts' ((Hit ((Get-Part Maximize).x + 5) 10) -eq 9)
    Check 'the title bar moves the window' ((Hit 200 10) -eq 2)
    Check 'the top edge resizes' ((Hit 200 1) -eq 12)
    Check 'the picture is not the title bar' ((Hit 200 200) -eq 1)
    Caption Maximize 9
    Check 'it maximizes' (Wait-For { Maximized })
    $client = $w.Client()
    Check 'a maximized window keeps its edges on the screen' ($client.right -le 3840 -and $w.ToScreen(0, 0).y -ge 0) "$($client.right), $($w.ToScreen(0, 0).y)"
    Caption Maximize 9
    Check 'and restores' (Wait-For { -not (Maximized) })

    Write-Host 'Next, previous and the list'
    Key N
    Check 'N plays the next file' (Wait-For { (Current) -eq 1 -and (Title-Is 'Hill walk 2.mp4') }) $w.Title()
    Key P
    Check 'P goes back' (Wait-For { (Current) -eq 0 }) (Current)
    $null = Wait-For { (Position) -gt 3.5 } 8
    Key P
    Check 'past 3 s P goes to the start' (Wait-For { (Current) -eq 0 -and (Position) -lt 2 }) (Position)
    Key PageDown
    Key PageDown
    Check 'numbers count as numbers in the order' (Wait-For { Title-Is 'Hill walk 10.mkv' }) $w.Title()
    Key PageUp
    Check 'PageUp goes back' (Wait-For { Title-Is 'Hill walk 2.mp4' }) $w.Title()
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
    $null = Wait-For { (Current) -eq 0 }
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
    Check 'a long name shows in a tooltip' (Wait-For { $w.Query(12, 0) -eq 15 } 2)
    Shot 'video-list-tooltip'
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

    Write-Host 'Narrow window'
    $w.Resize(100, 100)
    Start-Sleep -Milliseconds 300
    $client = $w.Client()
    Check 'the window has a smallest size' ($client.right -eq (Px 360) -and $client.bottom -eq (Px 200)) "$($client.right)x$($client.bottom)"
    Check 'a narrow window leaves out the volume bar and the speed' (-not (Get-Part Volume) -and -not (Get-Part Speed) -and (Get-Part Play) -and (Get-Part FullScreen))
    Move-Mouse 100 150
    Move-Mouse 101 150
    Shot 'video-narrow'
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
    $at = $w.Query(11, 0)
    $screen = $w.ToScreen($list.x + 20, $list.y + (Px 45))
    $null = $w.Send(0x020A, (-120 -shl 16), (At $screen.x $screen.y))
    $down = $w.Query(11, 0)
    $null = $w.Send(0x020A, (120 -shl 16), (At $screen.x $screen.y))
    Check 'the wheel scrolls the list' ($down -gt $at -or $w.Query(11, 0) -lt $down) "$at, $down, $($w.Query(11, 0))"
    Shot 'video-narrow-list'
    Key L

    Write-Host 'Open dialog'
    Control-Key O -Posted
    Check 'Ctrl O opens the dialog' (Wait-For { $w.Find('#32770') -ne [IntPtr]::Zero })
    $dialog = $w.Find('#32770')
    Check 'the dialog leaves the focus alone' (-not $w.HasFocus())
    $box = [Wren]::FileNameBox($dialog)
    Check 'the dialog has its file name box' ($box -ne [IntPtr]::Zero)
    [Wren]::SetText($box, "$trips\Hill walk 2.mp4")
    $w.PostTo($dialog, 0x0111, 1, 0)
    Check 'the chosen file plays' (Wait-For { Title-Is 'Hill walk 2.mp4' } 8) $w.Title()
    if ($w.Find('#32770') -ne [IntPtr]::Zero) { $w.PostTo($w.Find('#32770'), 0x0010, 0, 0) }

    Write-Host 'Close'
    Caption Close 20
    Check 'the close button ends Wren' ($w.ExitCode(5000) -eq 0)
}
finally {
    $w.Dispose()
}

Write-Host 'Empty window, drop and music'
$w = Start-Wren ''
try {
    Check 'the empty window' ((Kind) -eq 'empty' -and (Get-Part Open) -and -not (Get-Part Play))
    $client = $w.Client()
    Check 'it is small' ($client.right -eq (Px 576) -and $client.bottom -eq (Px 220)) "$($client.right)x$($client.bottom)"
    Shot 'empty'
    # The dialog runs inside the handling of the click, so it is posted and not waited for.
    $button = Get-Part Open
    $place = At ($button.x + 10) ($button.y + 10)
    $w.Post(0x0201, 1, $place)
    $w.Post(0x0202, 0, $place)
    Check 'the Open button opens the dialog' (Wait-For { $w.Find('#32770') -ne [IntPtr]::Zero })
    $w.PostTo($w.Find('#32770'), 0x0111, 2, 0)
    Check 'and it can be cancelled' (Wait-For { $w.Find('#32770') -eq [IntPtr]::Zero })

    $w.Drop(@("$songs\02 Quiet Harbour.flac"))
    Check 'a dropped file plays' (Wait-For { (Kind) -eq 'music' -and (Position) -gt 0.3 }) (Kind)
    $client = $w.Client()
    Check 'music keeps the small window' ($client.right -eq (Px 576) -and $client.bottom -eq (Px 220)) "$($client.right)x$($client.bottom)"
    Check 'its folder is the list' (Wait-For { (Count) -eq 4 }) (Count)
    Check 'music shows its controls' ((Shown) -and (Get-Part Play) -and -not (Get-Part FullScreen))
    Start-Sleep -Seconds 3
    Check 'and keeps showing them' (Shown)
    Shot 'music-cover'
    Key F
    Check 'music has no full screen' (-not (FullScreen))
    Key L
    Check 'the list makes a music window taller' (Wait-For { $w.Client().bottom -eq (Px 440) }) $w.Client().bottom
    Shot 'music-list'
    Key L
    Check 'and shorter again' (Wait-For { $w.Client().bottom -eq (Px 220) }) $w.Client().bottom
    Key N
    Check 'a file without tags' (Wait-For { Title-Is '03 untitled recording.flac' }) $w.Title()
    $null = Wait-For { (Position) -gt 0.5 }
    Shot 'music-no-cover'
    Key N
    Check 'a damaged file shows a message' (Wait-For { Message }) $w.Title()
    Shot 'damaged'
    Key P
    Check 'previous still works there' (Wait-For { Title-Is '03 untitled recording.flac' }) $w.Title()

    $w.Drop(@("$songs\02 Quiet Harbour.flac", "$songs\01 Rainy Terrace.flac"))
    Check 'several dropped files are the list, in order' (Wait-For { (Count) -eq 2 -and (Current) -eq 0 -and (Title-Is '01 Rainy Terrace.flac') }) "$(Count) $($w.Title())"
    Check 'music goes on with the next file' (Wait-For { (Current) -eq 1 } 9) (Current)
    Check 'the focus was never taken' (-not $w.HasFocus())

    $w.Drop(@($trips))
    Check 'a dropped folder opens its files' (Wait-For { (Count) -eq 4 -and (Title-Is $walk) } 8) "$(Count) $($w.Title())"
}
finally {
    $w.Dispose()
}

Write-Host 'Sound and picture while the controls fade and the list scrolls (AC2)'
foreach ($run in @(@('sync_1080p.mkv', ''), @('sync_4k10.mkv', ''), @('sync_1080p.mkv', ' --speed 1.5'),
        @('sync_4k10.mkv', ' --speed 2'))) {
    $file, $extra = $run
    $log = Join-Path $root "target\drive-$file$($extra -replace '[ -]', '').txt"
    $w = Start-Wren "--self-test `"$root\media\$file`" --seconds 30 --seeks 5$extra" $log
    try {
        $null = Wait-For { @(Get-Content $log) -match '^open ' } 25
        # Low enough that the files of the folder do not all fit.
        $w.Resize($w.Client().right, (Px 420))
        Key L
        $turns = 0
        $scrolled = 0
        $gone = $false
        while (-not $w.HasExited() -and $turns -lt 40) {
            # A mouse move brings the controls, and 2 s later they fade away again.
            $client = $w.Client()
            $x = [int]($client.right / 4) + 2 * ($turns % 20)
            try {
                $gone = $gone -or -not (Shown)
                Move-Mouse $x ([int]($client.bottom / 2))
                $list = Get-Part List
                if ($list) {
                    $screen = $w.ToScreen($list.x + 20, $list.y + (Px 45))
                    $direction = if ($turns % 4 -lt 2) { -120 } else { 120 }
                    foreach ($notch in 1..8) {
                        $null = $w.Send(0x020A, ($direction -shl 16), (At $screen.x $screen.y))
                        Start-Sleep -Milliseconds 60
                        $scrolled = [math]::Max($scrolled, $w.Query(11, 0))
                    }
                }
            }
            catch {
                # The test ends by itself, also between two messages.
                if ($w.ExitCode(5000) -eq -1) { throw }
            }
            $turns++
            Start-Sleep -Milliseconds 2400
        }
        $summary = @(Get-Content $log) -match '^summary '
        Write-Host "  $file$extra`: $summary"
        Check "$file$extra had the controls fading and the list scrolling" ($gone -and $scrolled -gt 0) "$gone, $scrolled"
        Check "$file$extra stays within 40 ms" ([bool]($summary -match 'result=pass'))
    }
    finally {
        $w.Dispose()
    }
}

Write-Host "$($script:checks - $script:failures.Count) of $script:checks checks passed"
if ($script:failures.Count -gt 0) {
    $script:failures | ForEach-Object { Write-Host "FAILED: $_" }
    exit 1
}
