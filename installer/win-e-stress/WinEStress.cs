// Presses Win + E many times and checks that each press brings a Daleris window to the front with keyboard focus.
// Run in the signed-in user's session, not elevated. Usage:
//   WinEStress.exe <presses> <log.csv> [holder=notepad|max|none] [burst=0..100 percent double presses] [gapMinMs] [gapMaxMs] [mode] [recoverMs]
// mode: load (every processor busy, most memory taken), suspend (the hook's process stopped for 2 s before each press),
// explorer (File Explorer ended before every fifth press), linger (checks the window still has the keyboard 7 s later),
// watch (presses come from a real keyboard; only the results are checked).
// Throughout it also counts Daleris taking the front with no press in the last 10 s (unprompted_front, must be 0) and
// windows kept ready that wait at once (most_ready_at_once, must be at most 1).
// "holder" is a window of this program put in front before each press. Build with the .NET Framework compiler:
//   csc /optimize /r:System.Windows.Forms.dll /r:System.Management.dll WinEStress.cs
// Install Daleris for Win + E first (daleris.exe --integration win-e-hook on ready-window on), with DALERIS_LOG set for
// the hook's own log, win-e-hook.log.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

static class WinEStress
{
    [StructLayout(LayoutKind.Sequential)]
    struct KEYBDINPUT { public ushort wVk; public ushort wScan; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Sequential)]
    struct MOUSEINPUT { public int dx; public int dy; public uint mouseData; public uint dwFlags; public uint time; public IntPtr dwExtraInfo; }
    [StructLayout(LayoutKind.Explicit)]
    struct INPUTUNION { [FieldOffset(0)] public KEYBDINPUT ki; [FieldOffset(0)] public MOUSEINPUT mi; }
    [StructLayout(LayoutKind.Sequential)]
    struct INPUT { public uint type; public INPUTUNION u; }
    [StructLayout(LayoutKind.Sequential)]
    struct RECT { public int Left, Top, Right, Bottom; }
    [StructLayout(LayoutKind.Sequential)]
    struct GUITHREADINFO { public int cbSize; public int flags; public IntPtr hwndActive; public IntPtr hwndFocus; public IntPtr hwndCapture; public IntPtr hwndMenuOwner; public IntPtr hwndMoveSize; public IntPtr hwndCaret; public RECT rcCaret; }

    [DllImport("user32.dll")] static extern uint SendInput(uint n, INPUT[] inputs, int size);
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint tid, ref GUITHREADINFO info);
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] static extern bool IsWindow(IntPtr h);
    [DllImport("user32.dll")] static extern bool ShowWindow(IntPtr h, int cmd);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder sb, int max);
    delegate bool EnumProc(IntPtr h, IntPtr l);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr l);
    [DllImport("dwmapi.dll")] static extern int DwmGetWindowAttribute(IntPtr h, int attr, out int value, int size);
    [DllImport("kernel32.dll")] static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
    [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);
    [DllImport("ntdll.dll")] static extern int NtSuspendProcess(IntPtr h);
    [DllImport("ntdll.dll")] static extern int NtResumeProcess(IntPtr h);

    [DllImport("kernel32.dll")] static extern bool GetSystemTimes(out long idle, out long kernel, out long user);

    /// How busy the processors were since the last look, in percent.
    class Cpu
    {
        long idle, total;
        public Cpu() { NextValue(); }
        public float NextValue()
        {
            long i, k, u;
            GetSystemTimes(out i, out k, out u);
            long t = k + u;
            float busy = t == total ? 0 : 100f * (1f - (float)(i - idle) / (t - total));
            idle = i; total = t;
            return busy;
        }
    }

    const uint KEYUP = 2, EXTENDED = 1;
    const ushort VK_LWIN = 0x5B, VK_E = 0x45;

    static INPUT Key(ushort vk, bool up)
    {
        var i = new INPUT { type = 1 };
        i.u.ki.wVk = vk;
        i.u.ki.dwFlags = (up ? KEYUP : 0) | (vk == VK_LWIN ? EXTENDED : 0);
        return i;
    }

    static void Send(params INPUT[] keys) { SendInput((uint)keys.Length, keys, Marshal.SizeOf(typeof(INPUT))); }

    static string ProcessName(IntPtr h)
    {
        uint pid; GetWindowThreadProcessId(h, out pid);
        try { return Process.GetProcessById((int)pid).ProcessName.ToLowerInvariant(); } catch { return "?"; }
    }

    static bool Cloaked(IntPtr h) { int v; return DwmGetWindowAttribute(h, 14, out v, 4) == 0 && v != 0; }

    static string ClassOf(IntPtr h) { var sb = new StringBuilder(256); GetClassName(h, sb, 256); return sb.ToString(); }

    /// Visible, uncloaked top-level windows of a process name (or of Explorer's folder class).
    static List<IntPtr> Windows(Func<IntPtr, bool> keep)
    {
        var list = new List<IntPtr>();
        EnumWindows((h, l) =>
        {
            if (IsWindowVisible(h) && !Cloaked(h) && keep(h))
            {
                list.Add(h);
                uint pid; GetWindowThreadProcessId(h, out pid);
                if (dalerisPids.Contains(pid)) lock (shownPids) shownPids.Add(pid);
            }
            return true;
        }, IntPtr.Zero);
        return list;
    }

    static long lastPress = -100000;

    /// Daleris processes started with --ready-window that have no window on screen: the ones waiting.
    static int WaitingReadyWindows()
    {
        int n = 0;
        using (var q = new System.Management.ManagementObjectSearcher("SELECT ProcessId, CommandLine FROM Win32_Process WHERE Name = 'daleris.exe'"))
        {
            foreach (System.Management.ManagementObject p in q.Get())
            {
                var cmd = (p["CommandLine"] as string) ?? "";
                if (!cmd.Contains("--ready-window")) continue;
                uint pid = (uint)p["ProcessId"];
                bool shown = false;
                EnumWindows((h, l) => { uint o; GetWindowThreadProcessId(h, out o); if (o == pid && IsWindowVisible(h) && !Cloaked(h)) shown = true; return true; }, IntPtr.Zero);
                // one that was shown for a press and is closing now isn't waiting
                if (!shown && !shownPids.Contains(pid)) n++;
            }
        }
        return n;
    }

    static HashSet<uint> dalerisPids = new HashSet<uint>();
    /// Daleris processes whose window was seen on screen.
    static HashSet<uint> shownPids = new HashSet<uint>();
    static long pidsAt = -1000;
    static Stopwatch clock = Stopwatch.StartNew();
    static bool IsDaleris(IntPtr h)
    {
        if (clock.ElapsedMilliseconds - pidsAt > 100)
        {
            dalerisPids.Clear();
            foreach (var p in Process.GetProcessesByName("daleris")) dalerisPids.Add((uint)p.Id);
            pidsAt = clock.ElapsedMilliseconds;
        }
        uint pid; GetWindowThreadProcessId(h, out pid);
        return dalerisPids.Contains(pid);
    }
    static bool IsExplorerFolder(IntPtr h) { return ClassOf(h) == "CabinetWClass"; }

    static int Main(string[] args)
    {
        int presses = int.Parse(args[0]);
        string log = args[1];
        string holder = args.Length > 2 ? args[2] : "notepad";
        int burst = args.Length > 3 ? int.Parse(args[3]) : 0;
        int gapMin = args.Length > 4 ? int.Parse(args[4]) : 300;
        int gapMax = args.Length > 5 ? int.Parse(args[5]) : 3000;
        // "suspend": before each press the hook's process is stopped for two seconds while keys are typed, so Windows
        // times the hook out, and then the press waits RecoverMs for it to come back
        bool suspend = args.Length > 6 && args[6] == "suspend";
        int recover = args.Length > 7 ? int.Parse(args[7]) : 12000;
        // "load": every processor busy and most of the memory taken, for the whole run
        bool load = args.Length > 6 && args[6] == "load";
        // "explorer": File Explorer is ended before every fifth press and starts again
        bool restartExplorer = args.Length > 6 && args[6] == "explorer";
        // "watch": presses come from the real keyboard (the host sends them); this only checks the result of each
        bool watch = args.Length > 6 && args[6] == "watch";
        if (load)
        {
            Thread.CurrentThread.Priority = ThreadPriority.Highest;
            for (int c = 0; c < Environment.ProcessorCount; c++)
                new Thread(() => { long x = 0; while (true) x++; }) { IsBackground = true, Priority = ThreadPriority.Normal }.Start();
            var hog = new Thread(() =>
            {
                var blocks = new List<byte[]>();
                for (int b = 0; b < 24; b++) { try { blocks.Add(new byte[256 * 1024 * 1024]); } catch { break; } }
                while (true) { foreach (var blk in blocks) for (int o = 0; o < blk.Length; o += 4096) blk[o]++; Thread.Sleep(500); }
            }) { IsBackground = true };
            hog.Start();
            Thread.Sleep(5000);
        }
        var rnd = new Random(12345);
        // another app's window in front before each press: a window of this program, on a thread of its own
        IntPtr holderWnd = IntPtr.Zero;
        if (holder == "notepad" || holder == "max")
        {
            var ready = new ManualResetEvent(false);
            var t = new Thread(() =>
            {
                var f = new System.Windows.Forms.Form { Text = "holder", Width = 640, Height = 420, StartPosition = System.Windows.Forms.FormStartPosition.Manual, Left = 60, Top = 60 };
                f.Controls.Add(new System.Windows.Forms.TextBox { Multiline = true, Dock = System.Windows.Forms.DockStyle.Fill });
                if (holder == "max") f.WindowState = System.Windows.Forms.FormWindowState.Maximized;
                f.Shown += (s, e) => { holderWnd = f.Handle; ready.Set(); };
                System.Windows.Forms.Application.Run(f);
            });
            t.SetApartmentState(ApartmentState.STA);
            t.IsBackground = true;
            t.Start();
            ready.WaitOne(5000);
        }
        var w = new StreamWriter(log, true) { AutoFlush = true };
        var cpu = new Cpu();
        // Daleris taking the front with no press in the last 10 s: a window that must never take it on its own
        int unprompted = 0;
        int maxWaiting = 0;
        var watcher = new Thread(() =>
        {
            IntPtr last = GetForegroundWindow();
            while (true)
            {
                var now = GetForegroundWindow();
                if (now != last)
                {
                    last = now;
                    uint pid; GetWindowThreadProcessId(now, out pid);
                    string name = "?";
                    try { name = Process.GetProcessById((int)pid).ProcessName.ToLowerInvariant(); } catch { }
                    if (name == "daleris" && clock.ElapsedMilliseconds - Interlocked.Read(ref lastPress) > 10000)
                    {
                        Interlocked.Increment(ref unprompted);
                        lock (w) w.WriteLine("# Daleris took the front with no press: pid " + pid + " at " + DateTime.Now.ToString("HH:mm:ss.fff"));
                    }
                }
                Thread.Sleep(20);
            }
        }) { IsBackground = true };
        watcher.Start();
        w.WriteLine("# start " + DateTime.Now.ToString("s") + " presses=" + presses + " holder=" + holder + " burst=" + burst + " gap=" + gapMin + "-" + gapMax);
        int ok = 0, background = 0, none = 0, explorer = 0, nofocus = 0;
        var times = new List<long>();
        for (int i = 0; i < presses; i++)
        {
            // nothing of Daleris's left on screen from before, and someone else's window in front
            var stopwatch = Stopwatch.StartNew();
            while (stopwatch.ElapsedMilliseconds < 3000)
            {
                var left = Windows(IsDaleris);
                left.AddRange(Windows(IsExplorerFolder));
                if (left.Count == 0) break;
                foreach (var h in left) PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero);
                Thread.Sleep(100);
            }
            if (holderWnd != IntPtr.Zero)
            {
                SetForegroundWindow(holderWnd);
                Thread.Sleep(80);
            }
            if (restartExplorer && i % 5 == 0)
            {
                foreach (var p in Process.GetProcessesByName("explorer")) { try { p.Kill(); } catch { } }
                Thread.Sleep(1500);
                if (Process.GetProcessesByName("explorer").Length == 0) Process.Start("explorer.exe");
                Thread.Sleep(8000);
                w.WriteLine("# File Explorer restarted");
                if (holderWnd != IntPtr.Zero) { SetForegroundWindow(holderWnd); Thread.Sleep(80); }
            }
            if (suspend)
            {
                Process hook = null;
                foreach (var p in Process.GetProcesses())
                {
                    if (!p.ProcessName.StartsWith("daleris-open")) continue;
                    try { if (hook == null || p.StartTime < hook.StartTime) hook = p; } catch { }
                }
                if (hook != null)
                {
                    IntPtr h = OpenProcess(0x0800, false, hook.Id);
                    NtSuspendProcess(h);
                    for (int k = 0; k < 6; k++) { Send(Key(0xA0, false)); Send(Key(0xA0, true)); Thread.Sleep(300); }
                    NtResumeProcess(h);
                    CloseHandle(h);
                    w.WriteLine("# suspended " + hook.ProcessName + " " + hook.Id + " for 2 s, waiting " + recover + " ms");
                }
                Thread.Sleep(recover);
                if (holderWnd != IntPtr.Zero) { SetForegroundWindow(holderWnd); Thread.Sleep(80); }
            }
            var before = new HashSet<IntPtr>(Windows(IsDaleris));
            bool twice = rnd.Next(100) < burst;
            int hold = rnd.Next(20, 140);
            var sw = Stopwatch.StartNew();
            Interlocked.Exchange(ref lastPress, clock.ElapsedMilliseconds);
            if (!watch)
            {
                Send(Key(VK_LWIN, false));
                Thread.Sleep(rnd.Next(10, 80));
                Send(Key(VK_E, false));
                Thread.Sleep(hold);
                Send(Key(VK_E, true));
                if (twice)
                {
                    Thread.Sleep(rnd.Next(30, 120));
                    Send(Key(VK_E, false));
                    Thread.Sleep(rnd.Next(20, 80));
                    Send(Key(VK_E, true));
                }
                Thread.Sleep(rnd.Next(5, 60));
                Send(Key(VK_LWIN, true));
            }
            else
            {
                twice = false;
                w.WriteLine("# waiting for a real press " + DateTime.Now.ToString("HH:mm:ss.fff"));
            }
            int want = twice ? 2 : 1;
            string result = "none";
            long at = -1;
            IntPtr fg = IntPtr.Zero;
            bool focused = false;
            while (sw.ElapsedMilliseconds < (watch ? 9000 : 4000))
            {
                fg = GetForegroundWindow();
                var now = Windows(IsDaleris);
                int fresh = 0;
                foreach (var h in now) if (!before.Contains(h)) fresh++;
                if (fresh >= want && fg != IntPtr.Zero && IsDaleris(fg) && !before.Contains(fg) && !Cloaked(fg))
                {
                    uint pid; uint tid = GetWindowThreadProcessId(fg, out pid);
                    var gi = new GUITHREADINFO { cbSize = Marshal.SizeOf(typeof(GUITHREADINFO)) };
                    focused = GetGUIThreadInfo(tid, ref gi) && gi.hwndFocus == fg;
                    if (focused) { result = "ok"; at = sw.ElapsedMilliseconds; break; }
                }
                Thread.Sleep(15);
            }
            // still in front a moment later: nothing else (a start menu, say) took the front from it
            if (result == "ok")
            {
                // "linger": long enough for the next window kept ready to start behind it
                Thread.Sleep(args.Length > 6 && args[6] == "linger" ? 7000 : 700);
                var later = GetForegroundWindow();
                // another window this press opened (the second of a double press) is fine
                bool ours = IsDaleris(later) && !before.Contains(later) && !Cloaked(later);
                if (later != fg && !ours) { result = "stolen(fg=" + ProcessName(later) + ")"; }
            }
            if (result != "ok" && !result.StartsWith("stolen"))
            {
                var now = Windows(IsDaleris);
                int fresh = 0;
                foreach (var h in now) if (!before.Contains(h)) fresh++;
                if (Windows(IsExplorerFolder).Count > 0) result = "explorer";
                else if (fresh > 0 && IsDaleris(fg) && !focused) result = "nofocus";
                else if (fresh > 0) result = "background(fg=" + ProcessName(fg) + ")";
                else result = "none";
            }
            if (result == "ok") { ok++; times.Add(at); }
            else if (result == "explorer") explorer++;
            else if (result == "nofocus") nofocus++;
            else if (result.StartsWith("background") || result.StartsWith("stolen")) background++;
            else none++;
            w.WriteLine(i + "," + (twice ? "double" : "single") + "," + result + "," + at + "," + DateTime.Now.ToString("HH:mm:ss.fff") + ",cpu=" + (int)cpu.NextValue());
            // close what opened, Explorer's windows too
            foreach (var h in Windows(IsDaleris)) if (!before.Contains(h)) PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero);
            foreach (var h in Windows(IsExplorerFolder)) PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero);
            Thread.Sleep(rnd.Next(gapMin, gapMax));
            int waiting = WaitingReadyWindows();
            if (waiting > maxWaiting) maxWaiting = waiting;
            if (waiting > 1) lock (w) w.WriteLine("# " + waiting + " windows kept ready at once");
        }
        times.Sort();
        string median = times.Count > 0 ? times[times.Count / 2].ToString() : "-";
        string p95 = times.Count > 0 ? times[(int)(times.Count * 0.95)].ToString() : "-";
        string max = times.Count > 0 ? times[times.Count - 1].ToString() : "-";
        Thread.Sleep(10000);
        int waitingAtEnd = WaitingReadyWindows();
        lock (w) w.WriteLine("# done ok=" + ok + " background=" + background + " nofocus=" + nofocus + " none=" + none + " explorer=" + explorer + " median_ms=" + median + " p95_ms=" + p95 + " max_ms=" + max
            + " unprompted_front=" + unprompted + " most_ready_at_once=" + maxWaiting + " ready_at_end=" + waitingAtEnd);
        w.Close();
        foreach (var h in Windows(IsDaleris)) PostMessage(h, 0x0010, IntPtr.Zero, IntPtr.Zero);
        return 0;
    }
}
