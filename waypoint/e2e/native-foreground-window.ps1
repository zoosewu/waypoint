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
    static void CheckOwn(uint target) {
        IntPtr current = GetForegroundWindow();
        uint pid; WindowProcess(current, out pid);
        var title = new StringBuilder(256); GetWindowText(current, title, title.Capacity);
        Console.WriteLine(pid == target && title.ToString() == "Waypoint Note" ? "FOCUSED" : "DENIED");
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
        timer.Tick += (sender, args) => {
            if (!command.IsCompleted) return;
            string value = command.Result;
            if (value == null || value == "stop") { Application.ExitThread(); return; }
            if (value == "a") Focus(a.Handle);
            else if (value == "b") Focus(b.Handle);
            else if (value == "own") CheckOwn(target);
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
