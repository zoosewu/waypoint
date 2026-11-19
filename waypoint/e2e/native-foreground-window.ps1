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
    static void Measure(IntPtr external, IntPtr source, IntPtr destination) {
        if (source == IntPtr.Zero || destination == IntPtr.Zero || !IsWindowVisible(source) || IsWindowVisible(destination)) {
            Console.WriteLine("INVALID_START"); return;
        }
        if (timeBeginPeriod(1) != 0) { Console.WriteLine("TIMER_UNAVAILABLE"); return; }
        var timer = Stopwatch.StartNew();
        if (!Focus(external)) { timeEndPeriod(1); Console.WriteLine("DENIED"); return; }
        // Keep pumping the Forms UI thread while the independent observer polls Win32.
        Task.Run(() => {
            try {
                long hidden = -1, previous = 0, largestInterval = 0;
                while (timer.ElapsedMilliseconds < 5000) {
                    long now = timer.ElapsedTicks;
                    largestInterval = Math.Max(largestInterval, now - previous);
                    previous = now;
                    if (!IsWindowVisible(source) && hidden < 0) hidden = now;
                    if (IsWindowVisible(destination) && hidden >= 0) {
                        Console.WriteLine("VISIBLE " + hidden + " " + timer.ElapsedTicks + " " + Stopwatch.Frequency + " " + largestInterval); return;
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
    public static void Run(uint target) {
        var a = new Form { Text = "Waypoint Focus A", Width = 260, Height = 100, Left = 60, Top = 60, StartPosition = FormStartPosition.Manual };
        var b = new Form { Text = "Waypoint Focus B", Width = 260, Height = 100, Left = 340, Top = 60, StartPosition = FormStartPosition.Manual };
        var timer = new Timer { Interval = 10 };
        Task<string> command = Task.Run(() => Console.ReadLine());
        IntPtr noteA = IntPtr.Zero, noteB = IntPtr.Zero;
        var known = new HashSet<IntPtr>();
        timer.Tick += (sender, args) => {
            if (!command.IsCompleted) return;
            string value = command.Result;
            if (value == null || value == "stop") { Application.ExitThread(); return; }
            if (value == "a" || value == "b") Console.WriteLine(Focus(value == "a" ? a.Handle : b.Handle) ? "FOCUSED" : "DENIED");
            else if (value == "own") Console.WriteLine(OwnNote(target) != IntPtr.Zero ? "FOCUSED" : "DENIED");
            else if (value == "baseline") { known.UnionWith(Notes(target)); Console.WriteLine("READY"); }
            else if (value == "capture-a" || value == "capture-b") {
                var added = Notes(target); added.RemoveAll(known.Contains);
                IntPtr handle = added.Count == 1 ? added[0] : IntPtr.Zero;
                known.Add(handle);
                if (value == "capture-a") noteA = handle; else noteB = handle;
                Console.WriteLine(handle != IntPtr.Zero && noteA != noteB ? "CAPTURED" : "DENIED");
            }
            else if (value == "measure-a") Measure(a.Handle, noteB, noteA);
            else if (value == "measure-b") Measure(b.Handle, noteA, noteB);
            else if (value == "a?") CheckExternal(a.Handle, target);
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
