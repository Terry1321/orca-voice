using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace OrcaVoiceV5 {
    /// <summary>Expected failure with a user-facing message.</summary>
    internal sealed class SwitchStopException : Exception {
        internal readonly string Status;
        internal SwitchStopException(string status, string message) : base(message) { Status = status; }
    }

    /// <summary>Deadline and cancellation of one switch request; checked before every visible action.</summary>
    internal sealed class SwitchStep {
        // Leaves room for the clipboard restore inside the 5000ms hard timeout.
        private const int WorkBudgetMs = 4300;
        private readonly Stopwatch _sw;
        private readonly Func<bool> _cancelled;

        internal SwitchStep(Stopwatch sw, Func<bool> cancelled) {
            _sw = sw;
            _cancelled = cancelled;
        }

        internal long ElapsedMs { get { return _sw.ElapsedMilliseconds; } }

        internal void Check() {
            if (_sw.ElapsedMilliseconds >= WorkBudgetMs) throw new SwitchStopException("timeout", "操作超时（>5s）");
            if (_cancelled != null && _cancelled()) throw new SwitchStopException("cancelled", "已取消切换");
        }

        internal bool WaitUntil(Func<bool> condition, int maxMs) {
            long until = _sw.ElapsedMilliseconds + maxMs;
            while (true) {
                if (condition()) return true;
                if (_sw.ElapsedMilliseconds >= until) return false;
                Check();
                Thread.Sleep(15);
            }
        }
    }

    /// <summary>
    /// v6.3.0: raises an already running app window with Win32 only (no simulated keys, never launches
    /// anything). One gate and one 5000ms hard timeout are shared with WeChatContactBridge, so two
    /// requests can never fight over the foreground. Never call from the WPF UI thread.
    /// </summary>
    internal static class AppWindowBridge {
        private const int HardTimeoutMs = 5000;
        private static readonly SemaphoreSlim _gate = new SemaphoreSlim(1, 1);

        private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [StructLayout(LayoutKind.Sequential)]
        internal struct RECT { public int Left, Top, Right, Bottom; }

        [StructLayout(LayoutKind.Sequential)]
        private struct POINT { public int X, Y; }

        [StructLayout(LayoutKind.Sequential)]
        private struct WINDOWPLACEMENT {
            public int length;
            public int flags;
            public int showCmd;
            public POINT ptMinPosition;
            public POINT ptMaxPosition;
            public RECT rcNormalPosition;
        }

        [DllImport("user32.dll")] private static extern bool EnumWindows(EnumWindowsProc cb, IntPtr lParam);
        [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern bool IsIconic(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern bool IsHungAppWindow(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern bool ShowWindowAsync(IntPtr hWnd, int nCmdShow);
        [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] private static extern bool SetForegroundWindow(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern bool BringWindowToTop(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr hWnd, uint cmd);
        [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("user32.dll")] private static extern bool AttachThreadInput(uint a, uint b, bool attach);
        [DllImport("kernel32.dll")] private static extern uint GetCurrentThreadId();
        [DllImport("user32.dll")] private static extern bool GetWindowPlacement(IntPtr hWnd, ref WINDOWPLACEMENT wp);
        [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] private static extern IntPtr GetWindowLongPtr(IntPtr hWnd, int index);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetWindowText(IntPtr hWnd, StringBuilder sb, int max);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr hWnd, StringBuilder sb, int max);
        [DllImport("dwmapi.dll")] private static extern int DwmGetWindowAttribute(IntPtr hWnd, int attr, out int value, int size);

        private const int SW_SHOW = 5;
        private const int SW_RESTORE = 9;
        private const uint GW_OWNER = 4;
        private const uint GA_ROOTOWNER = 3;
        private const int GWL_EXSTYLE = -20;
        private const long WS_EX_TOOLWINDOW = 0x80;
        private const int DWMWA_CLOAKED = 14;
        private const int MinMainWindowPx = 300;

        /// <summary>Serialises the work on a dedicated STA thread and always returns within 5000ms.</summary>
        internal static OrcaBridgeResult RunSerialized(string action, Func<bool> cancelled, Action<SwitchStep> work) {
            var sw = Stopwatch.StartNew();
            var result = new OrcaBridgeResult { Action = action, Status = "timeout", Detail = "操作超时（>5s）" };
            OrcaBridgeResult finished = null;
            var worker = new Thread(() => {
                var r = new OrcaBridgeResult { Action = action };
                bool entered = false;
                try {
                    entered = _gate.Wait(Math.Max(1, HardTimeoutMs - (int)sw.ElapsedMilliseconds));
                    if (!entered) throw new SwitchStopException("timeout", "操作超时（>5s）");
                    var step = new SwitchStep(sw, cancelled);
                    step.Check();
                    work(step);
                    r.Ok = true;
                    r.Status = "ok";
                } catch (SwitchStopException stop) {
                    r.Status = stop.Status;
                    r.Detail = stop.Message;
                } catch (Exception ex) {
                    UiLogger.Error("AppWindow", action + " unhandled " + ex.GetType().Name, ex);
                    r.Status = "failed";
                    r.Detail = "切换失败，请重试";
                } finally {
                    if (entered) _gate.Release();
                }
                Volatile.Write(ref finished, r);
            });
            worker.IsBackground = true;
            worker.SetApartmentState(ApartmentState.STA);
            worker.Start();
            worker.Join(HardTimeoutMs);
            result = Volatile.Read(ref finished) ?? result;
            UiLogger.Info("AppWindow", string.Format("{0} ok={1} status={2} elapsed={3}ms",
                action, result.Ok, result.Status, sw.ElapsedMilliseconds));
            return result;
        }

        internal static OrcaBridgeResult SwitchTo(SwitchAppDto dto, Func<bool> cancelled) {
            return RunSerialized("switch_app", cancelled, step => {
                if (dto.TargetId == "desktop") {
                    ShowDesktop(step);
                } else {
                    ActivateTarget(dto, step);
                }
            });
        }

        /// <summary>Finds, restores and raises the target, then verifies it really is in front.</summary>
        internal static IntPtr ActivateTarget(SwitchAppDto dto, SwitchStep step) {
            IntPtr hwnd = dto.TargetId == "orca" ? OrcaMainWindowBridge.FindOrcaMainHwnd() : FindWindowFor(dto);
            if (hwnd == IntPtr.Zero) throw new SwitchStopException("not_running", dto.Label + "未打开");
            step.Check();
            if (IsHungAppWindow(hwnd)) throw new SwitchStopException("hung", dto.Label + "没有响应");
            if (!IsWindowVisible(hwnd)) {
                ShowWindowAsync(hwnd, SW_SHOW);
                step.WaitUntil(() => IsWindowVisible(hwnd), 400);
            }
            if (IsIconic(hwnd)) {
                ShowWindowAsync(hwnd, SW_RESTORE);
                step.WaitUntil(() => !IsIconic(hwnd), 400);
            }
            if (!IsInFront(hwnd)) RaiseWindow(hwnd);
            if (!step.WaitUntil(() => IsInFront(hwnd) && !IsIconic(hwnd) && IsWindowVisible(hwnd), 600)) {
                throw new SwitchStopException("foreground_denied", "系统未允许切到" + dto.Label + "，请手动点击");
            }
            return hwnd;
        }

        /// <summary>True for the window itself or a dialog/popup it owns.</summary>
        internal static bool IsInFront(IntPtr hwnd) {
            IntPtr fg = GetForegroundWindow();
            return fg != IntPtr.Zero && (fg == hwnd || GetAncestor(fg, GA_ROOTOWNER) == hwnd);
        }

        private static void RaiseWindow(IntPtr hwnd) {
            IntPtr fg = GetForegroundWindow();
            uint pid;
            uint cur = GetCurrentThreadId();
            uint fgThread = fg != IntPtr.Zero && !IsHungAppWindow(fg) ? GetWindowThreadProcessId(fg, out pid) : 0;
            bool attached = fgThread != 0 && fgThread != cur && AttachThreadInput(fgThread, cur, true);
            try {
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);
            } finally {
                if (attached) AttachThreadInput(fgThread, cur, false);
            }
        }

        /// <summary>
        /// Processes are tried in priority order. If the target lists classes or titles, the window must
        /// match one of them, and only then may it be a hidden (tray) window.
        /// </summary>
        private static IntPtr FindWindowFor(SwitchAppDto dto) {
            bool strict = dto.WindowClasses.Length > 0 || dto.WindowTitles.Length > 0;
            foreach (string name in dto.Processes) {
                var pids = new HashSet<uint>();
                foreach (var p in Process.GetProcessesByName(name)) {
                    using (p) pids.Add((uint)p.Id);
                }
                if (pids.Count == 0) continue;
                IntPtr best = IntPtr.Zero;
                int bestRank = int.MaxValue;
                EnumWindows((h, l) => {
                    uint pid;
                    GetWindowThreadProcessId(h, out pid);
                    if (!pids.Contains(pid)) return true;
                    int rank = RankWindow(h, dto, strict);
                    if (rank < bestRank) {
                        bestRank = rank;
                        best = h;
                    }
                    return true;
                }, IntPtr.Zero);
                if (best != IntPtr.Zero) return best;
            }
            return IntPtr.Zero;
        }

        // Lower is better; int.MaxValue means "not a candidate". Ties keep the topmost window.
        private static int RankWindow(IntPtr h, SwitchAppDto dto, bool strict) {
            if (GetWindow(h, GW_OWNER) != IntPtr.Zero) return int.MaxValue;
            if ((GetWindowLongPtr(h, GWL_EXSTYLE).ToInt64() & WS_EX_TOOLWINDOW) != 0) return int.MaxValue;
            string title = ReadText(h, GetWindowText);
            if (title.Length == 0) return int.MaxValue;
            int rank = 0;
            if (strict) {
                if (Matches(dto.WindowClasses, ReadText(h, GetClassName))) rank = 0;
                else if (Matches(dto.WindowTitles, title)) rank = 1;
                else return int.MaxValue;
            }
            if (!IsWindowVisible(h)) return strict && HasMainWindowSize(h) ? rank + 20 : int.MaxValue;
            int cloaked;
            if (DwmGetWindowAttribute(h, DWMWA_CLOAKED, out cloaked, sizeof(int)) == 0 && cloaked != 0) rank += 10;
            return rank;
        }

        private static bool HasMainWindowSize(IntPtr h) {
            var wp = new WINDOWPLACEMENT { length = Marshal.SizeOf(typeof(WINDOWPLACEMENT)) };
            if (!GetWindowPlacement(h, ref wp)) return false;
            RECT r = wp.rcNormalPosition;
            return r.Right - r.Left >= MinMainWindowPx && r.Bottom - r.Top >= MinMainWindowPx;
        }

        private static string ReadText(IntPtr h, Func<IntPtr, StringBuilder, int, int> read) {
            var sb = new StringBuilder(256);
            read(h, sb, sb.Capacity);
            return sb.ToString().Trim();
        }

        private static bool Matches(string[] wanted, string actual) {
            return Array.Exists(wanted, w => string.Equals(w, actual, StringComparison.OrdinalIgnoreCase));
        }

        // MinimizeAll is idempotent; ToggleDesktop would bring every window back if already on the desktop.
        private static void ShowDesktop(SwitchStep step) {
            IntPtr before = GetForegroundWindow();
            string cls = before == IntPtr.Zero ? "" : ReadText(before, GetClassName);
            bool alreadyDesktop = before == IntPtr.Zero || cls == "Progman" || cls == "WorkerW" || cls == "Shell_TrayWnd";
            Type t = Type.GetTypeFromProgID("Shell.Application");
            if (t == null) throw new SwitchStopException("failed", "无法调用系统桌面功能");
            object shell = Activator.CreateInstance(t);
            try {
                t.InvokeMember("MinimizeAll", BindingFlags.InvokeMethod, null, shell, null);
            } finally {
                Marshal.FinalReleaseComObject(shell);
            }
            if (alreadyDesktop) return;
            if (!step.WaitUntil(() => GetForegroundWindow() != before || IsIconic(before), 900)) {
                throw new SwitchStopException("failed", "当前窗口无法最小化，未能回到桌面");
            }
        }
    }
}
