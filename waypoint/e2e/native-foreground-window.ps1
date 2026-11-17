param([Parameter(Mandatory)][uint32]$TargetProcessId)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -ReferencedAssemblies System.Windows.Forms,System.Drawing -TypeDefinition @'
using System;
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
    delegate bool Callback(IntPtr hwnd, IntPtr param);
    [DllImport("user32.dll")] static extern bool EnumWindows(Callback callback, IntPtr param);
    [DllImport("user32.dll", EntryPoint = "GetWindowThreadProcessId")] static extern uint WindowProcess(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr hwnd, StringBuilder text, int count);
    static void Focus(IntPtr handle) {
        uint current = GetCurrentThreadId();
        uint foreground = GetWindowThreadProcessId(GetForegroundWindow(), IntPtr.Zero);
        bool attached = foreground != current && AttachThreadInput(current, foreground, true);
        try { SetForegroundWindow(handle); }
        finally { if (attached) AttachThreadInput(current, foreground, false); }
        Console.WriteLine(GetForegroundWindow() == handle ? "FOCUSED" : "DENIED");
    }
    static void FocusOwn(uint target) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hwnd, param) => {
            uint pid; WindowProcess(hwnd, out pid);
            var title = new StringBuilder(256); GetWindowText(hwnd, title, title.Capacity);
            if (pid == target && title.ToString() == "Waypoint Note") { found = hwnd; return false; }
            return true;
        }, IntPtr.Zero);
        if (found == IntPtr.Zero) Console.WriteLine("NOTFOUND"); else Focus(found);
    }
    public static void Run(uint target) {
        var a = new Form { Text = "Waypoint Focus A", Width = 260, Height = 100, Left = 60, Top = 60, StartPosition = FormStartPosition.Manual };
        var b = new Form { Text = "Waypoint Focus B", Width = 260, Height = 100, Left = 340, Top = 60, StartPosition = FormStartPosition.Manual };
        var timer = new Timer { Interval = 10 };
        Task<string> command = Task.Run(() => Console.ReadLine());
        timer.Tick += (sender, args) => {
            if (!command.IsCompleted) return;
            string value = command.Result;
            if (value == null || value == "stop") { Application.ExitThread(); return; }
            if (value == "a") Focus(a.Handle);
            else if (value == "b") Focus(b.Handle);
            else if (value == "own") FocusOwn(target);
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
