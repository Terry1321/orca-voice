using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Linq;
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
        // Leaves room for the clipboard restore inside the hard timeout.
        internal const int ReserveMs = 700;
        /// <summary>Kept free at the very end, so the answer still leaves within the hard timeout.</summary>
        private const int AnswerMs = 100;
        private readonly int _budgetMs, _hardMs;
        private readonly Stopwatch _sw;
        private readonly Func<bool> _cancelled;

        internal SwitchStep(Stopwatch sw, int hardTimeoutMs, Func<bool> cancelled, int reserveMs = ReserveMs) {
            _budgetMs = hardTimeoutMs - reserveMs;
            _hardMs = hardTimeoutMs;
            _sw = sw;
            _cancelled = cancelled;
        }

        internal string ResultStatus = "ok", ResultDetail = "";

        /// <summary>The receipt of a request that went through; `status` other than "ok" shows it in amber.</summary>
        internal void Finish(string status, string detail) {
            ResultStatus = status;
            ResultDetail = detail;
        }

        internal void Check() {
            if (_sw.ElapsedMilliseconds >= _budgetMs) throw new SwitchStopException("timeout", "操作超时，已停止");
            if (_cancelled != null && _cancelled()) throw new SwitchStopException("cancelled", "已取消切换");
        }

        /// <summary>
        /// For taking back what this request itself left behind. Neither the used-up budget nor a cancellation
        /// stops it, only the hard timeout does: `Check` would refuse exactly when there is something to clean.
        /// </summary>
        internal bool WaitForCleanup(Func<bool> condition, int maxMs) {
            long until = Math.Min(_sw.ElapsedMilliseconds + maxMs, _hardMs - AnswerMs);
            while (_sw.ElapsedMilliseconds < until) {
                if (condition()) return true;
                Thread.Sleep(15);
            }
            return false;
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
    /// anything). Shares one lock with OrcaMainWindowBridge and WeChatContactBridge, so two
    /// requests can never fight over the foreground. Never call from the WPF UI thread.
    /// </summary>
    internal static class AppWindowBridge {
        private const int HardTimeoutMs = 5000;
        internal const string Standing = "standing_numbers";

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
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out RECT r);
        [DllImport("user32.dll")] private static extern bool GetClientRect(IntPtr hWnd, out RECT r);
        [DllImport("user32.dll")] private static extern bool ClientToScreen(IntPtr hWnd, ref POINT p);
        [DllImport("user32.dll")] private static extern uint GetDpiForWindow(IntPtr hWnd);
        [DllImport("dwmapi.dll")] private static extern int DwmGetWindowAttribute(IntPtr hWnd, int attr, out int value, int size);

        private const int SW_SHOWNOACTIVATE = 4;
        private const int SW_SHOW = 5;
        private const int SW_RESTORE = 9;
        private const uint GW_OWNER = 4;
        private const uint GA_ROOTOWNER = 3;
        private const int GWL_STYLE = -16;
        private const long WS_MINIMIZEBOX = 0x20000;
        private const int GWL_EXSTYLE = -20;
        private const long WS_EX_TOOLWINDOW = 0x80;
        private const int DWMWA_CLOAKED = 14;
        private const int MinMainWindowPx = 300;
        private const int MinimisedRank = 4;

        /// <summary>Serialises the work on a dedicated STA thread and always returns within the hard timeout.</summary>
        internal static OrcaBridgeResult RunSerialized(string action, int hardTimeoutMs, Func<bool> cancelled, Action<SwitchStep> work,
            int reserveMs = SwitchStep.ReserveMs) {
            var sw = Stopwatch.StartNew();
            var result = new OrcaBridgeResult { Action = action, Status = "timeout", Detail = "操作超时，已停止" };
            OrcaBridgeResult finished = null;
            var worker = new Thread(() => {
                var r = new OrcaBridgeResult { Action = action };
                bool entered = false;
                try {
                    entered = OrcaMainWindowBridge._opLock.Wait(Math.Max(1, hardTimeoutMs - (int)sw.ElapsedMilliseconds));
                    if (!entered) throw new SwitchStopException("timeout", "上一个操作还没结束，请稍后重试");
                    var step = new SwitchStep(sw, hardTimeoutMs, cancelled, reserveMs);
                    step.Check();
                    work(step);
                    r.Ok = true;
                    r.Status = step.ResultStatus;
                    r.Detail = step.ResultDetail;
                } catch (SwitchStopException stop) {
                    r.Status = stop.Status;
                    r.Detail = stop.Message;
                } catch (Exception ex) {
                    UiLogger.Error("AppWindow", action + " unhandled " + ex.GetType().Name, ex);
                    r.Status = "failed";
                    r.Detail = "切换失败，请重试";
                } finally {
                    if (entered) OrcaMainWindowBridge._opLock.Release();
                }
                Volatile.Write(ref finished, r);
            });
            worker.IsBackground = true;
            worker.SetApartmentState(ApartmentState.STA);
            worker.Start();
            worker.Join(hardTimeoutMs);
            result = Volatile.Read(ref finished) ?? result;
            // The numbers look after themselves about once a second; that is not worth a line each time.
            if (action == Standing) return result;
            UiLogger.Info("AppWindow", string.Format("{0} ok={1} status={2} elapsed={3}ms",
                action, result.Ok, result.Status, sw.ElapsedMilliseconds));
            return result;
        }

        internal static OrcaBridgeResult SwitchTo(SwitchAppDto dto, Func<bool> cancelled) {
            return RunSerialized("switch_app", HardTimeoutMs, cancelled, step => Activate(dto, step));
        }

        internal static void Activate(SwitchAppDto dto, SwitchStep step) {
            if (dto.TargetId == "desktop") ShowDesktop(step);
            else ActivateTarget(dto, step);
        }

        /// <summary>A dialog or another window that belongs to a main window.</summary>
        internal static bool HasOwner(IntPtr hwnd) { return GetWindow(hwnd, GW_OWNER) != IntPtr.Zero; }

        internal static IntPtr Foreground() { return GetForegroundWindow(); }

        internal static bool TryGetRect(IntPtr hwnd, out RECT r) {
            return GetWindowRect(hwnd, out r) && r.Right > r.Left && r.Bottom > r.Top;
        }

        /// <summary>
        /// The client area inside a picture of the whole window. A maximised window reaches a few invisible
        /// pixels beyond the screen, so distances must be measured from here and not from the window's corner.
        /// </summary>
        internal static System.Drawing.Rectangle ClientInWindow(IntPtr hwnd, RECT window) {
            RECT c;
            var origin = new POINT();
            if (!GetClientRect(hwnd, out c) || !ClientToScreen(hwnd, ref origin)) throw new SwitchStopException("capture_failed", "无法读取窗口位置，已停止");
            return new System.Drawing.Rectangle(origin.X - window.Left, origin.Y - window.Top, c.Right, c.Bottom);
        }

        internal static uint ProcessIdOf(IntPtr hwnd) {
            uint pid;
            GetWindowThreadProcessId(hwnd, out pid);
            return pid;
        }

        /// <summary>Lower-case name without extension; empty when the process is gone or protected.</summary>
        internal static string ProcessOf(IntPtr hwnd) {
            try {
                using (var p = Process.GetProcessById((int)ProcessIdOf(hwnd))) return p.ProcessName.ToLowerInvariant();
            } catch (ArgumentException) {
            } catch (InvalidOperationException) {
            }
            return "";
        }

        internal static string ClassOf(IntPtr hwnd) { return ReadText(hwnd, GetClassName); }

        internal static bool IsOwn(IntPtr hwnd) { return ProcessIdOf(hwnd) == (uint)Process.GetCurrentProcess().Id; }

        /// <summary>The desktop or the taskbar.</summary>
        internal static bool IsShell(IntPtr hwnd) {
            return Array.IndexOf(new[] { "Progman", "WorkerW", "Shell_TrayWnd" }, ReadText(hwnd, GetClassName)) >= 0;
        }

        /// <summary>Finds, restores and raises the target, then verifies it really is in front.</summary>
        internal static IntPtr ActivateTarget(SwitchAppDto dto, SwitchStep step) {
            IntPtr hwnd = FindWindowFor(dto);
            if (hwnd == IntPtr.Zero && Matches(dto.Processes, "Orca")) hwnd = OrcaMainWindowBridge.FindOrcaMainHwnd();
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
            // WeChat uses the same title and class for its login window.
            if (dto.TargetId == "wechat" && !IsWeChatMainSize(hwnd)) {
                throw new SwitchStopException("not_logged_in", "微信还没登录，请先登录");
            }
            return hwnd;
        }

        /// <summary>For requests that did not name the app: they never raise a window over the user's work.</summary>
        internal static IntPtr RequireFront(SwitchAppDto dto, SwitchStep step) {
            step.Check();
            IntPtr hwnd = FindWindowFor(dto);
            if (hwnd == IntPtr.Zero) throw new SwitchStopException("not_running", dto.Label + "未打开");
            if (!IsInFront(hwnd) || IsIconic(hwnd)) {
                throw new SwitchStopException("not_front", dto.Label + "不在最前，请先说「打开" + dto.Label + "」");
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
        /// The window the user is working in wins when it belongs to the target, so with two browsers open the
        /// one in front is meant. Otherwise processes are tried in priority order. If the target lists classes or titles, the window must
        /// match one of them. Only WeChat and Orca live in the tray, so only they may be hidden windows;
        /// helper windows such as browser prewarm or office shadow windows are never picked.
        /// </summary>
        private static IntPtr FindWindowFor(SwitchAppDto dto) {
            bool strict = dto.WindowClasses.Length > 0 || dto.WindowTitles.Length > 0;
            IntPtr fg = GetForegroundWindow();
            return Choose(dto.Processes, fg == IntPtr.Zero ? fg : GetAncestor(fg, GA_ROOTOWNER), name => {
                var found = new List<KeyValuePair<IntPtr, int>>();
                var pids = new HashSet<uint>();
                foreach (var p in Process.GetProcessesByName(name)) {
                    using (p) pids.Add((uint)p.Id);
                }
                if (pids.Count == 0) return found;
                EnumWindows((h, l) => {
                    uint pid;
                    GetWindowThreadProcessId(h, out pid);
                    if (pids.Contains(pid)) found.Add(new KeyValuePair<IntPtr, int>(h, RankWindow(h, dto, strict)));
                    return true;
                }, IntPtr.Zero);
                return found;
            });
        }

        /// <summary>`windowsOf` lists the windows of one process from top to bottom with their rank.</summary>
        internal static IntPtr Choose(string[] processes, IntPtr front, Func<string, List<KeyValuePair<IntPtr, int>>> windowsOf) {
            IntPtr first = IntPtr.Zero;
            foreach (string name in processes) {
                var usable = windowsOf(name).Where(w => w.Value != int.MaxValue).ToList();
                // Minimised, hidden and login windows rank lower and never count as the one in use.
                if (front != IntPtr.Zero && usable.Any(w => w.Key == front && w.Value < MinimisedRank)) return front;
                if (first == IntPtr.Zero && usable.Count > 0) first = usable.OrderBy(w => w.Value).First().Key;
            }
            return first;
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
            bool tray = dto.TargetId == "wechat" || dto.TargetId == "orca";
            if (!IsWindowVisible(h)) {
                if (!tray || !strict || !HasMainWindowSize(h)) return int.MaxValue;
                rank += 20;
            }
            if (IsIconic(h)) rank += MinimisedRank;
            if (dto.TargetId == "wechat" && !IsWeChatMainSize(h)) rank += 40;
            int cloaked;
            if (DwmGetWindowAttribute(h, DWMWA_CLOAKED, out cloaked, sizeof(int)) == 0 && cloaked != 0) rank += 10;
            return rank;
        }

        private static bool HasMainWindowSize(IntPtr h) {
            return NormalSizeAtLeast(h, MinMainWindowPx, MinMainWindowPx);
        }

        // Measured at 150%: the login window is about 295x387 logical pixels, the main window 948x733.
        private static bool IsWeChatMainSize(IntPtr h) {
            double scale = DpiScale(h);
            return NormalSizeAtLeast(h, 480 * scale, 400 * scale);
        }

        internal static double DpiScale(IntPtr h) {
            return Math.Max(96u, GetDpiForWindow(h)) / 96.0;
        }

        private static bool NormalSizeAtLeast(IntPtr h, double width, double height) {
            var wp = new WINDOWPLACEMENT { length = Marshal.SizeOf(typeof(WINDOWPLACEMENT)) };
            if (!GetWindowPlacement(h, ref wp)) return false;
            RECT r = wp.rcNormalPosition;
            return r.Right - r.Left >= width && r.Bottom - r.Top >= height;
        }

        private static string ReadText(IntPtr h, Func<IntPtr, StringBuilder, int, int> read) {
            var sb = new StringBuilder(256);
            read(h, sb, sb.Capacity);
            return sb.ToString().Trim();
        }

        /// <summary>Case-insensitive equality; a leading `*` means "ends with".</summary>
        internal static bool Matches(string[] wanted, string actual) {
            return Array.Exists(wanted, w => w.StartsWith("*", StringComparison.Ordinal)
                ? w.Length > 1 && actual.EndsWith(w.Substring(1), StringComparison.OrdinalIgnoreCase)
                : string.Equals(w, actual, StringComparison.OrdinalIgnoreCase));
        }

        // MinimizeAll is idempotent; ToggleDesktop would bring every window back if already on the desktop.
        private static void ShowDesktop(SwitchStep step) {
            var own = OwnVisibleWindows();
            Type t = Type.GetTypeFromProgID("Shell.Application");
            if (t == null) throw new SwitchStopException("failed", "无法调用系统桌面功能");
            object shell = Activator.CreateInstance(t);
            try {
                t.InvokeMember("MinimizeAll", BindingFlags.InvokeMethod, null, shell, null);
            } finally {
                Marshal.FinalReleaseComObject(shell);
            }
            bool clear = step.WaitUntil(() => !AnyOrdinaryWindowLeft(), 1500);
            foreach (IntPtr h in own) {
                if (IsIconic(h)) ShowWindowAsync(h, SW_SHOWNOACTIVATE);
            }
            if (!clear) throw new SwitchStopException("failed", "仍有窗口无法最小化，未能完全回到桌面");
        }

        private static List<IntPtr> OwnVisibleWindows() {
            uint self = (uint)Process.GetCurrentProcess().Id;
            var found = new List<IntPtr>();
            EnumWindows((h, l) => {
                uint pid;
                GetWindowThreadProcessId(h, out pid);
                if (pid == self && IsWindowVisible(h) && !IsIconic(h)) found.Add(h);
                return true;
            }, IntPtr.Zero);
            return found;
        }

        /// <summary>A normal window that could be minimised but still covers the desktop.</summary>
        private static bool AnyOrdinaryWindowLeft() {
            uint self = (uint)Process.GetCurrentProcess().Id;
            bool left = false;
            EnumWindows((h, l) => {
                uint pid;
                int cloaked;
                GetWindowThreadProcessId(h, out pid);
                if (pid == self || !IsWindowVisible(h) || IsIconic(h) || GetWindow(h, GW_OWNER) != IntPtr.Zero) return true;
                if ((GetWindowLongPtr(h, GWL_EXSTYLE).ToInt64() & WS_EX_TOOLWINDOW) != 0) return true;
                if ((GetWindowLongPtr(h, GWL_STYLE).ToInt64() & WS_MINIMIZEBOX) == 0 || ReadText(h, GetWindowText).Length == 0) return true;
                if (DwmGetWindowAttribute(h, DWMWA_CLOAKED, out cloaked, sizeof(int)) == 0 && cloaked != 0) return true;
                left = true;
                return false;
            }, IntPtr.Zero);
            return left;
        }
    }
}
