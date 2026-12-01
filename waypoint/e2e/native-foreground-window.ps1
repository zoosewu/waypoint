param([Parameter(Mandatory)][uint32]$TargetProcessId)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition @'
using System;
using System.Diagnostics;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading.Tasks;
using System.Windows.Forms;
public static class WaypointForegroundTest {
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, IntPtr pid);
    [DllImport("kernel32.dll")] static extern uint GetCurrentThreadId();
    [DllImport("user32.dll")] static extern bool AttachThreadInput(uint from, uint to, bool attach);
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr hwnd);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr hwnd);
    [DllImport("user32.dll")] static extern IntPtr GetDC(IntPtr hwnd);
    [DllImport("user32.dll")] static extern int ReleaseDC(IntPtr hwnd, IntPtr dc);
    [DllImport("gdi32.dll")] static extern uint GetPixel(IntPtr dc, int x, int y);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd, ref Point point);
    struct Rect { public int left, top, right, bottom; }
    struct Point { public int x, y; }
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("winmm.dll")] static extern uint timeBeginPeriod(uint period);
    [DllImport("winmm.dll")] static extern uint timeEndPeriod(uint period);
    delegate bool EnumWindow(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumWindow callback, IntPtr param);
    [DllImport("user32.dll", EntryPoint = "GetWindowThreadProcessId")] static extern uint WindowProcess(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int count);
    static bool Focus(IntPtr handle) {
        uint current = GetCurrentThreadId();
        uint foreground = GetWindowThreadProcessId(GetForegroundWindow(), IntPtr.Zero);
        bool attached = foreground != current && AttachThreadInput(current, foreground, true);
        try { SetForegroundWindow(handle); }
        finally { if (attached) AttachThreadInput(current, foreground, false); }
        return GetForegroundWindow() == handle;
    }
    static IntPtr OwnNote(uint target) {
        IntPtr current = GetForegroundWindow();
        return IsNote(current, target) ? current : IntPtr.Zero;
    }
    static bool IsNote(IntPtr hwnd, uint target) {
        uint pid; WindowProcess(hwnd, out pid);
        if (pid != target) return false;
        var title = new StringBuilder(256); GetWindowText(hwnd, title, title.Capacity);
        return title.ToString() == "Waypoint Note";
    }
    static List<IntPtr> Notes(uint target) {
        var result = new List<IntPtr>();
        EnumWindows((hwnd, ignored) => { if (IsNote(hwnd, target)) result.Add(hwnd); return true; }, IntPtr.Zero);
        return result;
    }
    static void Measure(IntPtr external, List<IntPtr> source, List<IntPtr> destination) {
        if (source.Count == 0 || destination.Count == 0 || !source.TrueForAll(IsWindowVisible) || destination.Exists(IsWindowVisible)) {
            Console.WriteLine("INVALID_START"); return;
        }
        if (timeBeginPeriod(1) != 0) { Console.WriteLine("TIMER_UNAVAILABLE"); return; }
        var timer = Stopwatch.StartNew();
        if (!Focus(external)) { timeEndPeriod(1); Console.WriteLine("DENIED"); return; }
        // Keep pumping the Forms UI thread while the independent observer polls Win32.
        Task.Run(() => {
            try {
                long hidden = -1, allHidden = -1, firstVisible = -1, allVisible = -1, previous = 0, largestInterval = 0;
                while (timer.ElapsedMilliseconds < 5000) {
                    long now = timer.ElapsedTicks;
                    largestInterval = Math.Max(largestInterval, now - previous);
                    previous = now;
                    if (allHidden < 0) {
                        int count = 0;
                        foreach (var handle in source) { if (IsWindowVisible(handle)) count++; }
                        if (count < source.Count && hidden < 0) hidden = now;
                        if (count == 0) allHidden = now;
                    }
                    int shown = 0;
                    foreach (var handle in destination) { if (IsWindowVisible(handle)) shown++; }
                    if (shown > 0 && firstVisible < 0) firstVisible = now;
                    if (shown == destination.Count && allVisible < 0) allVisible = now;
                    if (allHidden >= 0 && shown == destination.Count) {
                        Console.WriteLine("VISIBLE " + hidden + " " + now + " " + Stopwatch.Frequency + " " + largestInterval + " " + (allHidden - hidden) + " " + (allVisible - firstVisible)); return;
                    }
                    System.Threading.Thread.Sleep(1);
                }
                Console.WriteLine("TIMEOUT");
            } finally { timeEndPeriod(1); }
        });
    }
    static void CheckExternal(IntPtr handle, uint target) {
        IntPtr current = GetForegroundWindow();
        uint pid; WindowProcess(current, out pid);
        Console.WriteLine(current == handle ? "FOCUSED" : pid == target ? "LOST_TO_WAYPOINT" : "LOST_TO_OTHER");
    }
    static bool PixelFocusMatches(IntPtr expected, uint waypointPid) {
        var current = GetForegroundWindow();
        if (current == expected) return true;
        uint pid;
        WindowProcess(current, out pid);
        if (current == IntPtr.Zero || pid == 0) Console.WriteLine("FOCUS_UNAVAILABLE");
        else if (pid == waypointPid) Console.WriteLine("LOST_TO_WAYPOINT");
        else if (pid == (uint)Process.GetCurrentProcess().Id) Console.WriteLine("WRONG_TEST_WINDOW");
        else Console.WriteLine("INTERRUPTED_EXTERNAL");
        return false;
    }
    // Sample only the shared test marker while the intended external window owns focus.
    static void MeasurePixel(IntPtr sourceApp, IntPtr external, IntPtr source, bool toA, uint waypointPid) {
        // Screen DC pixels and client coordinates must use the same physical units.
        var previous = SetThreadDpiAwarenessContext(new IntPtr(-4));
        if (previous == IntPtr.Zero) { Console.WriteLine("DPI_CONTEXT_UNAVAILABLE"); return; }
        try { SampleMarker(sourceApp, external, source, toA, waypointPid); }
        finally { SetThreadDpiAwarenessContext(previous); }
    }
    static void SampleMarker(IntPtr sourceApp, IntPtr external, IntPtr source, bool toA, uint waypointPid) {
        if (!PixelFocusMatches(sourceApp, waypointPid)) return;
        Rect rect;
        if (!GetClientRect(source, out rect)) { Console.WriteLine("NO_RECT"); return; }
        var point = new Point { x = rect.right / 2, y = rect.bottom / 2 };
        if (!ClientToScreen(source, ref point)) { Console.WriteLine("NO_POINT"); return; }
        const uint a = 0x0080ff, b = 0xff8000; // COLORREF uses BGR.
        uint from = toA ? b : a, to = toA ? a : b;
        var dc = GetDC(IntPtr.Zero);
        if (dc == IntPtr.Zero) { Console.WriteLine("NO_SCREEN"); return; }
        try {
            if (GetPixel(dc, point.x, point.y) != from) {
                if (PixelFocusMatches(sourceApp, waypointPid)) {
                    bool exposed = GetAncestor(WindowFromPoint(point), 2) == source;
                    Console.WriteLine("SOURCE_MARKER_MISSING " + point.x + " " + point.y + " exposed=" + exposed + " color=" + GetPixel(dc, point.x, point.y));
                }
                return;
            }
            var timer = Stopwatch.StartNew();
            if (!Focus(external)) { Console.WriteLine("DENIED"); return; }
            long arrived = -1, previous = 0, largest = 0, gapStart = -1, gapTicks = 0;
            int gaps = 0, reversals = 0;
            uint last = from;
            while (timer.ElapsedMilliseconds < 5000) {
                uint pixel = GetPixel(dc, point.x, point.y);
                if (!PixelFocusMatches(external, waypointPid)) return;
                if (pixel == 0xffffffff) { Console.WriteLine("PIXEL_UNAVAILABLE"); return; }
                long now = timer.ElapsedTicks;
                largest = Math.Max(largest, now - previous);
                previous = now;
                if (pixel == to && arrived < 0) arrived = now;
                if (pixel != to && pixel != from && gapStart < 0) { gaps++; gapStart = now; }
                if ((pixel == to || pixel == from) && gapStart >= 0) { gapTicks += now - gapStart; gapStart = -1; }
                if (arrived >= 0 && last == to && pixel != to) reversals++;
                last = pixel;
                if (arrived >= 0 && now - arrived >= Stopwatch.Frequency / 10) {
                    if (gapStart >= 0) gapTicks += now - gapStart;
                    Console.WriteLine("PIXEL " + gaps + " " + reversals + " " + gapTicks + " " + largest + " " + arrived + " " + Stopwatch.Frequency); return;
                }
            }
            Console.WriteLine("DESTINATION_MARKER_MISSING");
        } finally { ReleaseDC(IntPtr.Zero, dc); }
    }
    public static void Run(uint target) {
        var a = new Form { Text = "Waypoint Focus A", Width = 260, Height = 100, Left = 60, Top = 60, StartPosition = FormStartPosition.Manual };
        var b = new Form { Text = "Waypoint Focus B", Width = 260, Height = 100, Left = 340, Top = 60, StartPosition = FormStartPosition.Manual };
        var timer = new Timer { Interval = 10 };
        Task<string> command = Task.Run(() => Console.ReadLine());
        var noteA = new List<IntPtr>(); var noteB = new List<IntPtr>();
        var known = new HashSet<IntPtr>();
        timer.Tick += (sender, args) => {
            if (!command.IsCompleted) return;
            string value = command.Result;
            if (value == null || value == "stop") { Application.ExitThread(); return; }
            if (value == "a" || value == "b") Console.WriteLine(Focus(value == "a" ? a.Handle : b.Handle) ? "FOCUSED" : "DENIED");
            else if (value == "own") Console.WriteLine(OwnNote(target) != IntPtr.Zero ? "FOCUSED" : "DENIED");
            else if (value == "baseline") { known.UnionWith(Notes(target)); Console.WriteLine("READY"); }
            else if (value == "resources") {
                using (var process = Process.GetProcessById((int)target)) {
                    Console.WriteLine("RESOURCES " + process.HandleCount + " " + process.PrivateMemorySize64);
                }
            }
            else if (value == "capture-a" || value == "capture-b") {
                var added = Notes(target); added.RemoveAll(known.Contains);
                known.UnionWith(added);
                if (value == "capture-a") noteA = added; else noteB = added;
                Console.WriteLine("CAPTURED " + added.Count);
            }
            else if (value == "measure-a") Measure(a.Handle, noteB, noteA);
            else if (value == "measure-b") Measure(b.Handle, noteA, noteB);
            else if (value == "pixel-a") MeasurePixel(b.Handle, a.Handle, noteB[0], true, target);
            else if (value == "pixel-b") MeasurePixel(a.Handle, b.Handle, noteA[0], false, target);
            else if (value == "a?") CheckExternal(a.Handle, target);
            else if (value == "owner-a" || value == "owner-b") {
                if (PixelFocusMatches(value == "owner-a" ? a.Handle : b.Handle, target)) Console.WriteLine("FOCUSED");
            }
            else if (value == "title") { b.Text = "Waypoint Focus Renamed"; Console.WriteLine("RENAMED"); }
            command = Task.Run(() => Console.ReadLine());
        };
        try {
            a.Show(); b.Show(); timer.Start(); Console.WriteLine("READY");
            Application.Run();
        } finally { timer.Dispose(); a.Dispose(); b.Dispose(); }
    }
}
'@
[WaypointForegroundTest]::Run($TargetProcessId)
