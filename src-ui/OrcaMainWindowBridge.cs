using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    internal sealed class OrcaBridgeResult {
        public bool Ok;
        public string Status = "failed";
        public string Action = "";
        public string BotName = "";
        public string Detail = "";
        public int WindowCountBefore = 0;
        public int WindowCountAfter = 0;
        public string ActiveWorkspace = "";
        public double ScrollBeforePct = -1;
        public double ScrollAfterPct = -1;
    }

    /// <summary>
    /// v6.1.1 In-Place Orca Main Window Bridge:
    /// - ZERO `--new-window` popouts! Strictly switches bots inside the single existing Orca Main Window
    ///   using `orca window focus main --json` + native .NET 4.8 UIAutomationClient exact NameProperty match.
    /// - Scrolls chat pages cleanly via native UIA `ScrollPattern` (`LargeDecrement` / `LargeIncrement`),
    ///   working even when keyboard focus is inside the bottom input box, with zero mouse hijack and
    ///   hardware `PageUp`/`PageDown` fallback only when `ScrollPattern` is unavailable.
    /// - Designed to run exclusively on background threads (`Task.Run`) so WPF UI thread never blocks!
    /// </summary>
    internal static class OrcaMainWindowBridge {
        private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool IsIconic(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

        [DllImport("user32.dll")]
        private static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll")]
        private static extern bool SetForegroundWindow(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool BringWindowToTop(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);

        [DllImport("user32.dll")]
        private static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);

        [DllImport("kernel32.dll")]
        private static extern uint GetCurrentThreadId();

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowText(IntPtr hWnd, StringBuilder sb, int maxCount);

        [StructLayout(LayoutKind.Sequential)]
        private struct INPUT {
            public uint type;
            public INPUTUNION U;
        }

        [StructLayout(LayoutKind.Explicit)]
        private struct INPUTUNION {
            [FieldOffset(0)] public KEYBDINPUT ki;
            [FieldOffset(0)] public MOUSEINPUT mi;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct KEYBDINPUT {
            public ushort wVk;
            public ushort wScan;
            public uint dwFlags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct MOUSEINPUT {
            public int dx;
            public int dy;
            public uint mouseData;
            public uint dwFlags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [DllImport("user32.dll", SetLastError = true)]
        private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

        private const uint INPUT_KEYBOARD = 1;
        private const uint KEYEVENTF_EXTENDEDKEY = 0x0001;
        private const uint KEYEVENTF_KEYUP = 0x0002;
        private const ushort VK_PRIOR = 0x21; // Page Up
        private const ushort VK_NEXT = 0x22;  // Page Down
        private const ushort VK_END = 0x23;
        private const ushort VK_HOME = 0x24;
        private const ushort VK_LCONTROL = 0xA2;
        private const ushort SCAN_PGUP = 0x49;
        private const ushort SCAN_PGDN = 0x51;
        private const ushort SCAN_HOME = 0x47;
        private const ushort SCAN_END = 0x4F;
        private const ushort SCAN_LCTRL = 0x1D;

        // P1-3: Serial mutual-exclusion gate + strict 5000ms total hard timeout across all bridge ops!
        // v6.3.0: AppWindowBridge takes the same lock, so no two operations ever fight over the foreground.
        internal static readonly SemaphoreSlim _opLock = new SemaphoreSlim(1, 1);
        private const int HardTimeoutMs = 5000;

        private static int RemainingBudgetMs(Stopwatch sw, int capMs, int minMs) {
            int rem = HardTimeoutMs - (int)sw.ElapsedMilliseconds;
            if (rem <= 0) return 0;
            if (rem < minMs) return rem;
            return Math.Min(capMs, rem);
        }

        private static OrcaBridgeResult MakeTimeoutResult(string action, string botName) {
            return new OrcaBridgeResult {
                Action = action,
                BotName = botName ?? "",
                Ok = false,
                Status = "failed",
                Detail = "操作超时（>5s）"
            };
        }

        private static OrcaBridgeResult ExecuteSerializedWithTimeout(
            string action,
            string botName,
            Func<Stopwatch, OrcaBridgeResult> work)
        {
            var sw = Stopwatch.StartNew();
            var task = System.Threading.Tasks.Task.Run(() => {
                int lockWaitMs = Math.Max(1, HardTimeoutMs - (int)sw.ElapsedMilliseconds);
                if (!_opLock.Wait(lockWaitMs)) {
                    return MakeTimeoutResult(action, botName);
                }
                try {
                    if (sw.ElapsedMilliseconds >= HardTimeoutMs) {
                        return MakeTimeoutResult(action, botName);
                    }
                    return work(sw);
                } catch (Exception ex) {
                    UiLogger.Error("OrcaBridge", action + " unhandled exception", ex);
                    return new OrcaBridgeResult {
                        Action = action,
                        BotName = botName ?? "",
                        Ok = false,
                        Status = "failed",
                        Detail = "操作失败：" + ex.Message
                    };
                } finally {
                    _opLock.Release();
                }
            });

            if (task.Wait(HardTimeoutMs)) {
                return task.Result;
            }
            UiLogger.Warn("OrcaBridge", action + " hard timeout (>5000ms) bot=" + (botName ?? ""));
            return MakeTimeoutResult(action, botName);
        }

        private static string ResolveOrcaExe() {
            string local = Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData);
            string cand = Path.Combine(local, "Programs", "orca", "resources", "bin", "orca.exe");
            return File.Exists(cand) ? cand : "orca.exe";
        }

        private static bool RunOrcaCli(string args, int timeoutMs, out string stdout, out string err) {
            stdout = "";
            err = "";
            try {
                var psi = new ProcessStartInfo {
                    FileName = ResolveOrcaExe(),
                    Arguments = args,
                    UseShellExecute = false,
                    RedirectStandardOutput = true,
                    RedirectStandardError = true,
                    CreateNoWindow = true,
                    StandardOutputEncoding = Encoding.UTF8,
                    StandardErrorEncoding = Encoding.UTF8
                };
                var keys = new List<string>();
                foreach (System.Collections.DictionaryEntry de in psi.EnvironmentVariables) {
                    string k = Convert.ToString(de.Key);
                    if (k != null && k.StartsWith("ORCA_", StringComparison.OrdinalIgnoreCase)) {
                        keys.Add(k);
                    }
                }
                foreach (string k in keys) psi.EnvironmentVariables.Remove(k);

                using (var p = Process.Start(psi)) {
                    if (p == null) { err = "无法启动 orca.exe"; return false; }
                    string outBuf = "";
                    string errBuf = "";
                    var tOut = new Thread(() => { try { outBuf = p.StandardOutput.ReadToEnd(); } catch { } }) { IsBackground = true };
                    var tErr = new Thread(() => { try { errBuf = p.StandardError.ReadToEnd(); } catch { } }) { IsBackground = true };
                    tOut.Start();
                    tErr.Start();
                    if (!p.WaitForExit(timeoutMs)) {
                        try { p.Kill(); } catch { }
                        err = "orca 命令超时";
                        return false;
                    }
                    tOut.Join(300);
                    tErr.Join(300);
                    stdout = outBuf ?? "";
                    err = errBuf ?? "";
                    return p.ExitCode == 0;
                }
            } catch (Exception ex) {
                err = ex.Message;
                return false;
            }
        }

        internal static List<string> QueryAvailableBotNames(int timeoutMs) {
            var names = new List<string>();
            string stdout, err;
            if (!RunOrcaCli("bot list --json", timeoutMs, out stdout, out err)) return names;
            try {
                var js = new JavaScriptSerializer();
                var root = js.Deserialize<Dictionary<string, object>>(stdout);
                if (root == null || !root.ContainsKey("ok") || !Convert.ToBoolean(root["ok"])) return names;
                var res = root["result"] as Dictionary<string, object>;
                var bots = res != null && res.ContainsKey("bots") ? res["bots"] as System.Collections.ArrayList : null;
                if (bots == null) return names;
                foreach (var item in bots) {
                    var bd = item as Dictionary<string, object>;
                    if (bd == null || !bd.ContainsKey("name")) continue;
                    string n = Convert.ToString(bd["name"]);
                    if (!string.IsNullOrWhiteSpace(n) && !names.Contains(n)) names.Add(n);
                }
            } catch { }
            return names;
        }

        internal static bool QueryWindowListSummary(int timeoutMs, out int windowCount, out string mainActiveWorkspace) {
            windowCount = 0;
            mainActiveWorkspace = "";
            string stdout, err;
            if (!RunOrcaCli("window list --json", timeoutMs, out stdout, out err)) return false;
            try {
                var js = new JavaScriptSerializer();
                var root = js.Deserialize<Dictionary<string, object>>(stdout);
                if (root == null || !root.ContainsKey("ok") || !Convert.ToBoolean(root["ok"])) return false;
                var res = root["result"] as Dictionary<string, object>;
                var wins = res != null && res.ContainsKey("windows") ? res["windows"] as System.Collections.ArrayList : null;
                if (wins == null) return false;
                windowCount = wins.Count;
                foreach (var item in wins) {
                    var wd = item as Dictionary<string, object>;
                    if (wd == null) continue;
                    string key = wd.ContainsKey("windowKey") ? Convert.ToString(wd["windowKey"]) : "";
                    if (key == "main" && wd.ContainsKey("view")) {
                        var view = wd["view"] as Dictionary<string, object>;
                        var aw = view != null && view.ContainsKey("activeWorkspace") ? view["activeWorkspace"] as Dictionary<string, object> : null;
                        if (aw != null) {
                            string h = aw.ContainsKey("hostId") ? Convert.ToString(aw["hostId"]) : "";
                            string wk = aw.ContainsKey("workspaceKey") ? Convert.ToString(aw["workspaceKey"]) : "";
                            mainActiveWorkspace = h + "|" + wk;
                        }
                    }
                }
                return true;
            } catch {
                return false;
            }
        }

        internal static IntPtr FindOrcaMainHwnd() {
            IntPtr exactMain = IntPtr.Zero;
            IntPtr fallbackOrca = IntPtr.Zero;
            EnumWindows((h, lParam) => {
                if (!IsWindowVisible(h)) return true;
                uint pid;
                GetWindowThreadProcessId(h, out pid);
                try {
                    using (var p = Process.GetProcessById((int)pid)) {
                        if (!string.Equals(p.ProcessName, "Orca", StringComparison.OrdinalIgnoreCase)) return true;
                    }
                } catch {
                    return true;
                }
                var sb = new StringBuilder(256);
                GetWindowText(h, sb, sb.Capacity);
                string title = sb.ToString().Trim();
                if (string.Equals(title, "Orca", StringComparison.OrdinalIgnoreCase)) {
                    exactMain = h;
                    return false;
                }
                if (fallbackOrca == IntPtr.Zero && !string.IsNullOrEmpty(title)) {
                    fallbackOrca = h;
                }
                return true;
            }, IntPtr.Zero);
            return exactMain != IntPtr.Zero ? exactMain : fallbackOrca;
        }

        private static bool FocusMainWindow(Stopwatch sw, out IntPtr hwnd) {
            // P1-3 optimization: if Orca main window is already foreground & not minimized,
            // skip spawning `orca window focus main --json` to slash consecutive-scroll latency!
            IntPtr existing = FindOrcaMainHwnd();
            if (existing != IntPtr.Zero && GetForegroundWindow() == existing && !IsIconic(existing)) {
                hwnd = existing;
                return true;
            }

            int focusBudget = RemainingBudgetMs(sw, 1500, 250);
            if (focusBudget <= 0) {
                hwnd = IntPtr.Zero;
                return false;
            }
            string stdout, err;
            RunOrcaCli("window focus main --json", focusBudget, out stdout, out err);
            hwnd = FindOrcaMainHwnd();
            if (hwnd == IntPtr.Zero) return false;
            if (IsIconic(hwnd)) ShowWindow(hwnd, 9);
            IntPtr curFg = GetForegroundWindow();
            if (curFg != hwnd) {
                uint curThread = GetCurrentThreadId();
                uint fgPid;
                uint fgThread = (curFg != IntPtr.Zero) ? GetWindowThreadProcessId(curFg, out fgPid) : 0;
                bool attached = false;
                if (fgThread != 0 && fgThread != curThread) {
                    attached = AttachThreadInput(fgThread, curThread, true);
                }
                BringWindowToTop(hwnd);
                SetForegroundWindow(hwnd);
                if (attached) AttachThreadInput(fgThread, curThread, false);
            }
            return true;
        }

        private static AutomationElement FindSidebarBotCard(AutomationElement root, Rect rootRect, string botName) {
            var walker = TreeWalker.ControlViewWalker;
            double sidebarRight = rootRect.X + Math.Min(760.0, rootRect.Width * 0.42);
            var cond = new AndCondition(
                new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Text),
                new PropertyCondition(AutomationElement.NameProperty, botName));
            var matches = root.FindAll(TreeScope.Descendants, cond);
            for (int i = 0; i < matches.Count; i++) {
                var el = matches[i];
                Rect r;
                try { r = el.Current.BoundingRectangle; } catch { continue; }
                if (r.Width <= 0 || r.Height <= 0 || r.X >= sidebarRight) continue;
                var p1 = walker.GetParent(el);
                var p2 = p1 != null ? walker.GetParent(p1) : null;
                if (p2 != null && p2.Current.ControlType == ControlType.Group) {
                    object patObj;
                    if (p2.TryGetCurrentPattern(InvokePattern.Pattern, out patObj)) {
                        return p2;
                    }
                }
            }
            return null;
        }

        private static bool TryExpandBotsSection(AutomationElement root, Rect rootRect) {
            double sidebarRight = rootRect.X + Math.Min(760.0, rootRect.Width * 0.42);
            var btnCond = new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Button);
            var btns = root.FindAll(TreeScope.Descendants, btnCond);
            for (int i = 0; i < btns.Count; i++) {
                var b = btns[i];
                try {
                    Rect r = b.Current.BoundingRectangle;
                    if (r.Width <= 0 || r.X >= sidebarRight) continue;
                    string name = b.Current.Name ?? "";
                    if (name.StartsWith("展开 Bots", StringComparison.OrdinalIgnoreCase)
                        || name.StartsWith("Expand Bots", StringComparison.OrdinalIgnoreCase)) {
                        object invObj;
                        if (b.TryGetCurrentPattern(InvokePattern.Pattern, out invObj)) {
                            ((InvokePattern)invObj).Invoke();
                            Thread.Sleep(200);
                            return true;
                        }
                    }
                } catch { }
            }
            return false;
        }

        /// <summary>
        /// In-place bot switch inside the single existing Orca Main Window (ZERO `--new-window`!),
        /// serialized via `_opLock` with strict 5000ms total hard timeout.
        /// </summary>
        internal static OrcaBridgeResult SwitchBotInPlace(string botName) {
            if (string.IsNullOrWhiteSpace(botName)) {
                return new OrcaBridgeResult { Action = "switch_bot", BotName = "", Detail = "未指定目标机器人" };
            }
            return ExecuteSerializedWithTimeout("switch_bot", botName.Trim(), sw => SwitchBotInPlaceCore(botName.Trim(), sw));
        }

        private static OrcaBridgeResult SwitchBotInPlaceCore(string botName, Stopwatch sw) {
            var res = new OrcaBridgeResult { Action = "switch_bot", BotName = botName };
            int countBefore = 0;
            string wsBefore = "";
            int preBudget = RemainingBudgetMs(sw, 1200, 250);
            bool beforeOk = preBudget > 0 && QueryWindowListSummary(preBudget, out countBefore, out wsBefore);
            res.WindowCountBefore = beforeOk ? countBefore : -1;

            IntPtr hwnd;
            if (!FocusMainWindow(sw, out hwnd)) {
                res.Detail = sw.ElapsedMilliseconds >= HardTimeoutMs ? "操作超时（>5s）" : "未找到已运行的 Orca 主窗口";
                return res;
            }
            if (sw.ElapsedMilliseconds >= HardTimeoutMs) {
                return MakeTimeoutResult("switch_bot", botName);
            }

            try {
                var root = AutomationElement.FromHandle(hwnd);
                Rect rootRect = root.Current.BoundingRectangle;
                var card = FindSidebarBotCard(root, rootRect, botName);
                if (card == null && sw.ElapsedMilliseconds < HardTimeoutMs - 400 && TryExpandBotsSection(root, rootRect)) {
                    card = FindSidebarBotCard(root, rootRect, botName);
                }
                if (card == null) {
                    res.Detail = "未在 Orca 主窗左侧栏找到「" + botName + "」（请确认侧边栏已展开）";
                    return res;
                }

                object siObj;
                if (card.TryGetCurrentPattern(ScrollItemPattern.Pattern, out siObj)) {
                    try { ((ScrollItemPattern)siObj).ScrollIntoView(); } catch { }
                }
                var inv = (InvokePattern)card.GetCurrentPattern(InvokePattern.Pattern);
                inv.Invoke();

                int settleMs = Math.Min(450, Math.Max(0, HardTimeoutMs - (int)sw.ElapsedMilliseconds - 350));
                if (settleMs > 0) Thread.Sleep(settleMs);

                // P2-1: Explicitly verify post-switch QueryWindowListSummary; never silently reuse countBefore!
                int countAfter = 0;
                string wsAfter = "";
                int postBudget = RemainingBudgetMs(sw, 1200, 200);
                bool afterOk = postBudget > 0 && QueryWindowListSummary(postBudget, out countAfter, out wsAfter);
                res.WindowCountAfter = afterOk ? countAfter : -1;
                res.ActiveWorkspace = afterOk ? wsAfter : wsBefore;

                if (!afterOk) {
                    UiLogger.Warn("OrcaBridge", "SwitchBotInPlace post-check QueryWindowListSummary failed/timed-out bot=" + botName);
                } else if (beforeOk && countBefore > 0 && countAfter > countBefore) {
                    res.Detail = string.Format("异常检测到新窗口（{0}->{1}）", countBefore, countAfter);
                    return res;
                }
                res.Ok = true;
                res.Status = "switched";
                res.Detail = afterOk
                    ? ("已原地切到 " + botName + "（0 新建窗口）")
                    : ("已原地切到 " + botName + "（窗口数后置核验超时未确认）");
                UiLogger.Info("OrcaBridge", string.Format("SwitchBotInPlace OK bot={0} beforeOk={1} afterOk={2} wins={3}->{4} ws={5} elapsed={6}ms",
                    botName, beforeOk, afterOk, res.WindowCountBefore, res.WindowCountAfter, res.ActiveWorkspace, sw.ElapsedMilliseconds));
                return res;
            } catch (Exception ex) {
                res.Detail = "原地切换失败：" + ex.Message;
                UiLogger.Error("OrcaBridge", "SwitchBotInPlace failed bot=" + botName, ex);
                return res;
            }
        }

        private static AutomationElement FindChatScrollContainer(AutomationElement root, Rect rootRect) {
            // Priority 1: Exact Orca chat container (`ControlType.Group` named "对话" / "Conversation" / "Chat")
            var scrollCond = new AndCondition(
                new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Group),
                new PropertyCondition(AutomationElement.IsScrollPatternAvailableProperty, true));
            var groups = root.FindAll(TreeScope.Descendants, scrollCond);
            AutomationElement bestFallback = null;
            double bestArea = 0;

            for (int i = 0; i < groups.Count; i++) {
                var g = groups[i];
                try {
                    string name = (g.Current.Name ?? "").Trim();
                    Rect r = g.Current.BoundingRectangle;
                    if (r.Width < 250 || r.Height < 180) continue;
                    var sp = (ScrollPattern)g.GetCurrentPattern(ScrollPattern.Pattern);
                    if (!sp.Current.VerticallyScrollable) continue;

                    if (name == "对话"
                        || string.Equals(name, "Conversation", StringComparison.OrdinalIgnoreCase)
                        || string.Equals(name, "Chat", StringComparison.OrdinalIgnoreCase)) {
                        return g;
                    }
                    // Fallback: widest vertically scrollable container in the center chat region (skip sidebar & right inspector)
                    if (r.X >= rootRect.X + 400 && r.Width >= 500 && r.Height >= 300) {
                        double area = r.Width * r.Height;
                        if (area > bestArea) {
                            bestArea = area;
                            bestFallback = g;
                        }
                    }
                } catch { }
            }
            return bestFallback;
        }

        private static void SendHardwarePageKey(bool up) {
            ushort vk = up ? VK_PRIOR : VK_NEXT;
            ushort scan = up ? SCAN_PGUP : SCAN_PGDN;
            var inputs = new INPUT[2];
            inputs[0].type = INPUT_KEYBOARD;
            inputs[0].U.ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = KEYEVENTF_EXTENDEDKEY };
            inputs[1].type = INPUT_KEYBOARD;
            inputs[1].U.ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP };
            SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
        }

        private static void SendHardwareEdgeKey(bool top) {
            ushort vk = top ? VK_HOME : VK_END;
            ushort scan = top ? SCAN_HOME : SCAN_END;
            var inputs = new INPUT[4];
            inputs[0].type = INPUT_KEYBOARD;
            inputs[0].U.ki = new KEYBDINPUT { wVk = VK_LCONTROL, wScan = SCAN_LCTRL, dwFlags = 0 };
            inputs[1].type = INPUT_KEYBOARD;
            inputs[1].U.ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = KEYEVENTF_EXTENDEDKEY };
            inputs[2].type = INPUT_KEYBOARD;
            inputs[2].U.ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP };
            inputs[3].type = INPUT_KEYBOARD;
            inputs[3].U.ki = new KEYBDINPUT { wVk = VK_LCONTROL, wScan = SCAN_LCTRL, dwFlags = KEYEVENTF_KEYUP };
            SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT)));
        }

        /// <summary>
        /// Scroll the active Orca Main Window chat page ("up" | "down" | "top" | "bottom"),
        /// serialized via `_opLock` with strict 5000ms total hard timeout.
        /// Primary: native UIA `ScrollPattern` (`LargeDecrement`/`LargeIncrement`/`SetScrollPercent`),
        /// working even when cursor is inside the input box, zero mouse movement!
        /// Fallback: hardware `PageUp`/`PageDown`/`Ctrl+Home`/`Ctrl+End` ONLY after verifying focus
        /// is NOT trapped inside `ControlType.Edit` (P2-1).
        /// </summary>
        internal static OrcaBridgeResult ScrollChatPage(string direction) {
            string normDir = (direction ?? "down").Trim().ToLowerInvariant();
            if (normDir != "up" && normDir != "down" && normDir != "top" && normDir != "bottom") {
                normDir = "down";
            }
            string action = "scroll_" + normDir;
            return ExecuteSerializedWithTimeout(action, "", sw => ScrollChatPageCore(normDir, action, sw));
        }

        private static OrcaBridgeResult ScrollChatPageCore(string direction, string action, Stopwatch sw) {
            var res = new OrcaBridgeResult { Action = action };
            bool isUp = (direction == "up");
            bool isTop = (direction == "top");
            bool isBottom = (direction == "bottom");

            IntPtr hwnd;
            if (!FocusMainWindow(sw, out hwnd)) {
                res.Detail = sw.ElapsedMilliseconds >= HardTimeoutMs ? "操作超时（>5s）" : "未找到已运行的 Orca 主窗口";
                return res;
            }
            if (sw.ElapsedMilliseconds >= HardTimeoutMs) {
                return MakeTimeoutResult(action, "");
            }

            try {
                var root = AutomationElement.FromHandle(hwnd);
                Rect rootRect = root.Current.BoundingRectangle;
                var chatEl = FindChatScrollContainer(root, rootRect);
                if (chatEl != null) {
                    var sp = (ScrollPattern)chatEl.GetCurrentPattern(ScrollPattern.Pattern);
                    double before = sp.Current.VerticalScrollPercent;
                    res.ScrollBeforePct = Math.Round(before, 2);

                    if ((isUp || isTop) && before <= 0.1) {
                        res.Ok = true;
                        res.Status = "at_boundary";
                        res.ScrollAfterPct = res.ScrollBeforePct;
                        res.Detail = "已到顶部";
                        return res;
                    }
                    if ((!isUp && !isTop) && before >= 99.9) {
                        res.Ok = true;
                        res.Status = "at_boundary";
                        res.ScrollAfterPct = res.ScrollBeforePct;
                        res.Detail = "已到底部";
                        return res;
                    }

                    if (isTop) {
                        sp.SetScrollPercent(ScrollPattern.NoScroll, 0.0);
                    } else if (isBottom) {
                        sp.SetScrollPercent(ScrollPattern.NoScroll, 100.0);
                    } else {
                        sp.Scroll(ScrollAmount.NoAmount, isUp ? ScrollAmount.LargeDecrement : ScrollAmount.LargeIncrement);
                    }
                    Thread.Sleep(140);
                    double after = sp.Current.VerticalScrollPercent;
                    res.ScrollAfterPct = Math.Round(after, 2);
                    res.Ok = true;
                    bool moved = Math.Abs(after - before) >= 0.05;
                    res.Status = moved ? "scrolled" : "at_boundary";
                    if (!moved) {
                        res.Detail = (isUp || isTop) ? "已到顶部" : "已到底部";
                    } else if (isTop) {
                        res.Detail = "已回顶部";
                    } else if (isBottom) {
                        res.Detail = "已滚到底部";
                    } else {
                        res.Detail = isUp ? "已向上翻页" : "已向下翻页";
                    }
                    UiLogger.Info("OrcaBridge", string.Format("ScrollChatPage UIA dir={0} pct={1:0.0}->{2:0.0} status={3} elapsed={4}ms",
                        direction, before, after, res.Status, sw.ElapsedMilliseconds));
                    return res;
                }

                // P2-1: Before hardware fallback, verify focus is NOT inside a ControlType.Edit input box!
                try {
                    var focused = AutomationElement.FocusedElement;
                    if (focused != null && focused.Current.ControlType == ControlType.Edit) {
                        bool shifted = false;
                        try {
                            root.SetFocus();
                            Thread.Sleep(40);
                            var afterFocus = AutomationElement.FocusedElement;
                            shifted = (afterFocus == null || afterFocus.Current.ControlType != ControlType.Edit);
                        } catch { }
                        if (!shifted) {
                            res.Ok = false;
                            res.Status = "failed";
                            res.Detail = "当前页面无原生滚动容器且焦点在输入框内，已避免误发翻页键";
                            UiLogger.Warn("OrcaBridge", "ScrollChatPage fallback aborted: focus stuck in ControlType.Edit");
                            return res;
                        }
                    }
                } catch { }

                // Fallback for non-chat views: hardware PageUp / PageDown / Ctrl+Home / Ctrl+End
                if (isTop || isBottom) {
                    SendHardwareEdgeKey(isTop);
                    res.Detail = isTop ? "已回顶部（Ctrl+Home）" : "已滚到底部（Ctrl+End）";
                } else {
                    SendHardwarePageKey(isUp);
                    res.Detail = isUp ? "已向上翻页（PageUp）" : "已向下翻页（PageDown）";
                }
                res.Ok = true;
                res.Status = "scrolled";
                UiLogger.Info("OrcaBridge", "ScrollChatPage fallback hardware key dir=" + direction);
                return res;
            } catch (Exception ex) {
                res.Detail = "翻页失败：" + ex.Message;
                UiLogger.Error("OrcaBridge", "ScrollChatPage failed dir=" + direction, ex);
                return res;
            }
        }
    }
}
