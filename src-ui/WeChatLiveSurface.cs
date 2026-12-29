using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    /// <summary>
    /// The real WeChat window. Text comes from UI Automation when WeChat exposes its search box and list
    /// there (older versions), otherwise from OCR (Weixin 4.x exposes nothing). Both feed the same flow.
    /// Every click and key re-checks deadline, foreground, window position and held keys right before a
    /// single SendInput call, so there is no waiting between the last check and the input.
    /// </summary>
    internal sealed class WeChatLiveSurface : IWeChatSurface {
        [StructLayout(LayoutKind.Sequential)]
        private struct POINT { public int X, Y; }

        [StructLayout(LayoutKind.Sequential)]
        private struct GUITHREADINFO {
            public int cbSize;
            public int flags;
            public IntPtr hwndActive, hwndFocus, hwndCapture, hwndMenuOwner, hwndMoveSize, hwndCaret;
            public AppWindowBridge.RECT rcCaret;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct KEYBDINPUT {
            public ushort wVk, wScan;
            public uint dwFlags, time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct MOUSEINPUT {
            public int dx, dy;
            public uint mouseData, dwFlags, time;
            public IntPtr dwExtraInfo;
        }

        // Size 40 is the x64 size of the native INPUT union.
        [StructLayout(LayoutKind.Explicit, Size = 40)]
        private struct INPUT {
            [FieldOffset(0)] public uint type;
            [FieldOffset(8)] public KEYBDINPUT ki;
            [FieldOffset(8)] public MOUSEINPUT mi;
        }

        [DllImport("user32.dll", SetLastError = true)] private static extern uint SendInput(uint n, INPUT[] inputs, int size);
        [DllImport("user32.dll")] private static extern short GetAsyncKeyState(int vk);
        [DllImport("user32.dll")] private static extern int GetSystemMetrics(int index);
        [DllImport("user32.dll")] private static extern bool GetCursorPos(out POINT p);
        [DllImport("user32.dll")] private static extern bool SetCursorPos(int x, int y);
        [DllImport("user32.dll")] private static extern IntPtr WindowFromPoint(POINT p);
        [DllImport("user32.dll")] private static extern IntPtr GetAncestor(IntPtr hWnd, uint flags);
        [DllImport("user32.dll")] private static extern bool GetGUIThreadInfo(uint thread, ref GUITHREADINFO info);
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out AppWindowBridge.RECT r);
        [DllImport("user32.dll")] private static extern bool ClientToScreen(IntPtr hWnd, ref POINT p);

        private const uint INPUT_MOUSE = 0, INPUT_KEYBOARD = 1;
        private const uint KEYEVENTF_KEYUP = 0x0002;
        private const uint MOVE_ABSOLUTE_VIRTUAL = 0x0001 | 0x8000 | 0x4000;
        private const uint LEFT_DOWN = 0x0002, LEFT_UP = 0x0004, RIGHT_DOWN = 0x0008, RIGHT_UP = 0x0010;
        private const int SM_SWAPBUTTON = 23, SM_XVIRTUALSCREEN = 76, SM_YVIRTUALSCREEN = 77, SM_CXVIRTUALSCREEN = 78, SM_CYVIRTUALSCREEN = 79;
        private const uint GA_ROOT = 2;
        private const int AutomationLimitMs = 700, CleanupMs = 400;
        private const ushort VK_LCONTROL = 0xA2, SCAN_LCONTROL = 0x1D;
        private const ushort VK_V = 0x56, SCAN_V = 0x2F;
        private const ushort VK_ESCAPE = 0x1B, SCAN_ESCAPE = 0x01;
        // Mouse buttons, Shift, Ctrl, Alt, Win.
        private static readonly int[] HeldInputs = { 0x01, 0x02, 0x04, 0x10, 0x11, 0x12, 0x5B, 0x5C };
        private const int LastMouseButton = 0x04;

        private readonly IntPtr _main;
        private readonly SwitchStep _step;
        private readonly AppWindowBridge.RECT _rect;
        private readonly double _scale;
        private readonly bool _useAutomation;
        private ClipboardBackup _clipboard;
        /// <summary>The window the last ReadLeft looked at; null for the main window.</summary>
        private WeChatDropdown _dropdown;
        private bool _pressed, _clicked;

        /// <summary>`readsText`: false when the caller only needs pictures and one click.</summary>
        internal WeChatLiveSurface(IntPtr main, SwitchStep step, bool readsText = true) {
            _main = main;
            _step = step;
            if (!GetWindowRect(main, out _rect) || _rect.Right <= _rect.Left || _rect.Bottom <= _rect.Top) {
                throw new SwitchStopException("capture_failed", "无法读取微信窗口位置，已停止");
            }
            _scale = AppWindowBridge.DpiScale(main);
            if (!readsText) return;
            // A slow or hanging UI Automation tree only costs its time limit; OCR takes over.
            _useAutomation = !HidesContent(AppWindowBridge.ProcessOf(main), AppWindowBridge.ClassOf(main))
                && HasAutomationSearch(AutomationLines() ?? new List<ScreenLine>());
            UiLogger.Info("WeChatContact", "text source=" + (_useAutomation ? "uia" : "ocr"));
        }

        internal AppWindowBridge.RECT Rect { get { return _rect; } }

        /// <summary>
        /// Weixin 4.x draws itself with Qt and exposes nothing (measured: class Qt51514QWindowIcon). With many
        /// chats the useless walk took its whole limit, and the search then ran out of time.
        /// </summary>
        internal static bool HidesContent(string process, string windowClass) {
            return string.Equals(process, "Weixin", StringComparison.OrdinalIgnoreCase)
                || (windowClass.StartsWith("Qt", StringComparison.Ordinal) && windowClass.EndsWith("QWindowIcon", StringComparison.Ordinal));
        }

        internal Bitmap CaptureMain() {
            _step.Check();
            RequireSameWindow();
            return WeChatVision.Capture(_main, _rect.Right - _rect.Left, _rect.Bottom - _rect.Top);
        }

        /// <summary>The app list is user-editable, so the contact flow checks the owner by itself.</summary>
        internal static void RequireWeChatProcess(IntPtr main) {
            uint pid;
            GetWindowThreadProcessId(main, out pid);
            using (var p = Process.GetProcessById((int)pid)) {
                if (p.ProcessName.Equals("Weixin", StringComparison.OrdinalIgnoreCase)
                    || p.ProcessName.Equals("WeChat", StringComparison.OrdinalIgnoreCase)) return;
            }
            throw new SwitchStopException("not_wechat", "找到的窗口不是微信，已停止");
        }

        public List<ScreenLine> ReadTop(string name) {
            return Read(image => ReadTop(image, _scale, name));
        }

        public List<ScreenLine> ReadLeft(ScreenLine box, string name, bool results) {
            _dropdown = null;
            if (!results) return Read(image => ReadSessions(image, _scale, box, name));
            if (!_useAutomation) {
                var dropdown = WeChatDropdown.Find(_main, _rect, box).FirstOrDefault();
                if (dropdown != null) return ReadDropdown(dropdown, box, name);
            }
            return Read(image => ReadResults(image, _scale, box, name));
        }

        public int CountDropdowns(ScreenLine box) { return WeChatDropdown.Find(_main, _rect, box).Count; }

        private List<ScreenLine> ReadDropdown(WeChatDropdown dropdown, ScreenLine box, string name) {
            _step.Check();
            RequireSameWindow();
            _dropdown = dropdown;
            var r = dropdown.Rect;
            try {
                using (var image = WeChatVision.Capture(dropdown.Handle, r.Right - r.Left, r.Bottom - r.Top)) {
                    return ReadDropdown(image, _scale, box, name, r, _rect);
                }
            } catch (SwitchStopException) {
                // Closed or resized while it was being read: the next poll looks again.
                if (dropdown.Unchanged()) throw;
                return new List<ScreenLine>();
            }
        }

        internal static List<ScreenLine> ReadDropdown(Bitmap image, double scale, ScreenLine box, string name,
            AppWindowBridge.RECT from, AppWindowBridge.RECT main) {
            return ReadResults(image, scale, box, name, new RectangleF(0, 0, 1, 1), l => WeChatDropdown.ToMain(l, from, main));
        }

        private List<ScreenLine> Read(Func<Bitmap, List<ScreenLine>> ocr) {
            _step.Check();
            RequireSameWindow();
            if (_useAutomation) {
                var lines = AutomationLines();
                if (lines == null) throw new SwitchStopException("uia_timeout", "读取微信窗口超时，已停止");
                return lines;
            }
            using (var image = WeChatVision.Capture(_main, _rect.Right - _rect.Left, _rect.Bottom - _rect.Top)) {
                return ocr(image);
            }
        }

        // The readings of the search corner and the chat title were measured on a real Weixin 4.2 window;
        // the row-by-row reading adds short names.
        internal static List<ScreenLine> ReadTop(Bitmap image, double scale, string name) {
            double max = (WeChatSearchLogic.TextWidth(name) * 1.6 + 50) * scale / image.Width;
            var rows = WeChatVision.ReadRows(image, new RectangleF(0, 0, 0.9f, 0.15f), scale,
                l => l.W <= max, l => WeChatSearchLogic.IsName(l, name));
            WeChatSearchLogic.Merge(rows, WeChatVision.ReadBoth(image, new RectangleF(0.03f, 0, 0.39f, 0.15f)));
            return WeChatSearchLogic.Merge(rows, WeChatVision.Read(image, new RectangleF(0.22f, 0, 0.68f, 0.14f), false));
        }

        internal static List<ScreenLine> ReadSessions(Bitmap image, double scale, ScreenLine box, string name) {
            double unit = scale / image.Width, width = WeChatSearchLogic.TextWidth(name);
            return WeChatVision.ReadRows(image, new RectangleF(0, 0, 0.5f, 0.95f), scale, l =>
                WeChatSearchLogic.InLeftColumn(l, box) && l.Y >= box.Bottom && l.W >= width * 0.7 * unit && l.W <= (width * 1.3 + 5) * unit,
                l => WeChatSearchLogic.IsName(l, name));
        }

        /// <summary>Results drawn inside the main window (older versions).</summary>
        internal static List<ScreenLine> ReadResults(Bitmap image, double scale, ScreenLine box, string name) {
            return ReadResults(image, scale, box, name, new RectangleF(0, 0, 0.5f, 0.95f), l => l);
        }

        /// <summary>
        /// Section headers and names, in fractions of the main window. `toMain` converts from the picture,
        /// which is either the main window or the separate results window.
        /// </summary>
        private static List<ScreenLine> ReadResults(Bitmap image, double scale, ScreenLine box, string name, RectangleF region,
            Func<ScreenLine, ScreenLine> toMain) {
            const double longestHeader = 90;
            double max = Math.Max(longestHeader, WeChatSearchLogic.TextWidth(name) * 1.3 + 45) * scale / image.Width;
            Func<ScreenLine, bool> inColumn = l => {
                var m = toMain(l);
                return WeChatSearchLogic.InLeftColumn(m, box) && m.Y >= box.Bottom;
            };
            var rows = WeChatVision.ReadRows(image, region, scale, l => l.W <= max && inColumn(l), l => WeChatSearchLogic.IsName(l, name));
            return WeChatSearchLogic.Merge(rows, WeChatVision.ReadBoth(image, region).Where(inColumn)).Select(toMain).ToList();
        }

        private static bool HasAutomationSearch(List<ScreenLine> lines) {
            return lines.Count > 3 && WeChatSearchLogic.FindSearchBox(lines) != null;
        }

        /// <summary>Null when the walk took too long: it cannot be interrupted, so it is left behind.</summary>
        private List<ScreenLine> AutomationLines() {
            return RunLimited(WalkAutomation, AutomationLimitMs);
        }

        internal static T RunLimited<T>(Func<T> work, int limitMs) where T : class {
            T result = null;
            var worker = new Thread(() => {
                try {
                    Volatile.Write(ref result, work());
                } catch (Exception ex) {
                    UiLogger.Warn("WeChatContact", "automation read failed: " + ex.GetType().Name);
                }
            });
            worker.IsBackground = true;
            worker.Start();
            worker.Join(limitMs);
            return Volatile.Read(ref result);
        }

        /// <summary>Empty when WeChat does not expose its content.</summary>
        private List<ScreenLine> WalkAutomation() {
            var lines = new List<ScreenLine>();
            try {
                var root = AutomationElement.FromHandle(_main);
                var wanted = new OrCondition(
                    new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Edit),
                    new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.ListItem),
                    new PropertyCondition(AutomationElement.ControlTypeProperty, ControlType.Text));
                foreach (AutomationElement el in root.FindAll(TreeScope.Descendants, wanted)) {
                    var line = ToLine(el);
                    // A list item and the label inside it are the same row.
                    if (line != null && !lines.Any(o => o.Text == line.Text && Math.Abs(o.CenterY - line.CenterY) < 0.02)) lines.Add(line);
                }
            } catch (ElementNotAvailableException) {
            } catch (COMException) {
            }
            return lines;
        }

        private ScreenLine ToLine(AutomationElement el) {
            var r = el.Current.BoundingRectangle;
            if (r.IsEmpty || r.Width <= 0 || r.Height <= 0) return null;
            string text = el.Current.Name ?? "";
            double x = r.X, w = r.Width, h = r.Height;
            if (el.Current.ControlType == ControlType.Edit) {
                object pattern;
                if (el.TryGetCurrentPattern(ValuePattern.Pattern, out pattern)) {
                    string value = ((ValuePattern)pattern).Current.Value;
                    if (!string.IsNullOrEmpty(value)) text = value;
                }
                // Same proportions as the label OCR sees inside the box.
                x += h;
                w = Math.Min(w, 1.8 * h);
            }
            double width = _rect.Right - _rect.Left, height = _rect.Bottom - _rect.Top;
            return new ScreenLine { Text = text, X = (x - _rect.Left) / width, Y = (r.Y - _rect.Top) / height, W = w / width, H = h / height };
        }

        public void Click(ScreenLine target) {
            var p = new POINT {
                X = _rect.Left + (int)(target.CenterX * (_rect.Right - _rect.Left)),
                Y = _rect.Top + (int)(target.CenterY * (_rect.Bottom - _rect.Top))
            };
            int vx = GetSystemMetrics(SM_XVIRTUALSCREEN), vy = GetSystemMetrics(SM_YVIRTUALSCREEN);
            int vw = GetSystemMetrics(SM_CXVIRTUALSCREEN), vh = GetSystemMetrics(SM_CYVIRTUALSCREEN);
            bool swapped = GetSystemMetrics(SM_SWAPBUTTON) != 0;
            int dx = (int)Math.Round((p.X - vx) * 65535.0 / Math.Max(1, vw - 1));
            int dy = (int)Math.Round((p.Y - vy) * 65535.0 / Math.Max(1, vh - 1));
            POINT before;
            bool restore = GetCursorPos(out before);
            SendChecked(new[] {
                Mouse(dx, dy, MOVE_ABSOLUTE_VIRTUAL),
                Mouse(dx, dy, MOVE_ABSOLUTE_VIRTUAL | (swapped ? RIGHT_DOWN : LEFT_DOWN)),
                Mouse(dx, dy, MOVE_ABSOLUTE_VIRTUAL | (swapped ? RIGHT_UP : LEFT_UP))
            }, () => {
                // The list may have moved since it was read; the same point could now be another row.
                if (_dropdown != null && !_dropdown.Unchanged()) {
                    throw new SwitchStopException(WeChatContactBridge.ResultsMoved, "微信搜索结果还在变化，已停止，请重试");
                }
                if (GetAncestor(WindowFromPoint(p), GA_ROOT) != (_dropdown != null ? _dropdown.Handle : _main)) {
                    throw new SwitchStopException("covered", "微信窗口被其他窗口挡住，已停止");
                }
            });
            if (restore) SetCursorPos(before.X, before.Y);
        }

        public void BackupClipboard() { _clipboard = ClipboardBackup.Capture(); }

        public void PasteName(string name) {
            Paste(name, RequireUntouchedSearchBox);
        }

        /// <summary>
        /// For the message box, right after it was clicked. Any key or button the user pressed since then may
        /// have moved the focus, so it stops the paste.
        /// </summary>
        internal void PasteDraft(string text) {
            Paste(text, RequireHandsOff);
            ForgetOwnClick();
        }

        internal void RequireHandsOff() {
            AnyInputHeld();
            if (_pressed) throw new SwitchStopException("hands_on", "操作期间有键盘或鼠标输入，已停止");
        }

        /// <summary>From here on every press is the user's.</summary>
        internal void ForgetOwnClick() {
            AnyInputHeld();
            _pressed = _clicked = false;
        }

        private void Paste(string text, Action lastCheck) {
            _clipboard.PutTemporaryText(text);
            SendChecked(new[] {
                Key(VK_LCONTROL, SCAN_LCONTROL, false),
                Key(VK_V, SCAN_V, false),
                Key(VK_V, SCAN_V, true),
                Key(VK_LCONTROL, SCAN_LCONTROL, true)
            }, lastCheck);
        }

        /// <summary>
        /// Last check before the paste. WeChat may not expose its text cursor, so any key or mouse button
        /// pressed since the search box was clicked counts as "the focus may be elsewhere".
        /// </summary>
        private void RequireUntouchedSearchBox() {
            if (_pressed || !CursorInSearchZoneOrHidden()) {
                throw new SwitchStopException("search_unverified", "操作期间焦点可能已离开微信搜索框，已停止");
            }
        }

        public void RestoreClipboard() {
            if (_clipboard != null) _clipboard.Restore();
        }

        /// <summary>
        /// Works after a timeout or a cancellation too, which is when the search box is left full. Only time is
        /// forgiven: WeChat must still be in front at the same place, nothing held down, and no mouse button
        /// used since the name was typed, because then the key could close something else.
        /// </summary>
        public void CloseSearch() {
            if (!_step.WaitForCleanup(() => !AnyInputHeld(), CleanupMs)) throw new SwitchStopException("input_held", "请松开键盘和鼠标后重试");
            RequireSameWindow();
            if (_clicked) throw new SwitchStopException("hands_on", "操作期间有鼠标点击，已停止");
            SendAll(new[] { Key(VK_ESCAPE, SCAN_ESCAPE, false), Key(VK_ESCAPE, SCAN_ESCAPE, true) });
        }

        public void Pause(int ms) { _step.WaitUntil(() => false, ms); }

        public bool CursorMayBeInSearchBox() {
            ForgetOwnClick();
            return CursorInSearchZoneOrHidden();
        }

        /// <summary>Also remembers presses that were already released again (low bit).</summary>
        private bool AnyInputHeld() {
            bool held = false;
            foreach (int key in HeldInputs) {
                short state = GetAsyncKeyState(key);
                if (state != 0) _pressed = true;
                if (state != 0 && key <= LastMouseButton) _clicked = true;
                if ((state & 0x8000) != 0) held = true;
            }
            return held;
        }

        private bool CursorInSearchZoneOrHidden() {
            uint pid;
            uint thread = GetWindowThreadProcessId(_main, out pid);
            var gui = new GUITHREADINFO { cbSize = Marshal.SizeOf(typeof(GUITHREADINFO)) };
            if (!GetGUIThreadInfo(thread, ref gui) || gui.hwndCaret == IntPtr.Zero || gui.rcCaret.Bottom <= gui.rcCaret.Top) return true;
            var p = new POINT { X = gui.rcCaret.Left, Y = (gui.rcCaret.Top + gui.rcCaret.Bottom) / 2 };
            if (!ClientToScreen(gui.hwndCaret, ref p)) return true;
            return p.X <= _rect.Left + (_rect.Right - _rect.Left) * 0.45 && p.Y <= _rect.Top + (_rect.Bottom - _rect.Top) * 0.15;
        }

        private void RequireSameWindow() {
            AppWindowBridge.RECT now;
            if (!AppWindowBridge.IsInFront(_main) && !WeChatDropdown.IsInFront(_main)) throw new SwitchStopException("focus_lost", "微信窗口失去焦点，已停止");
            if (!GetWindowRect(_main, out now) || now.Left != _rect.Left || now.Top != _rect.Top
                || now.Right != _rect.Right || now.Bottom != _rect.Bottom) {
                throw new SwitchStopException("window_moved", "微信窗口位置变了，已停止");
            }
        }

        private void SendChecked(INPUT[] inputs, Action lastCheck) {
            if (!_step.WaitUntil(() => !AnyInputHeld(), 600)) {
                throw new SwitchStopException("input_held", "请松开键盘和鼠标后重试");
            }
            _step.Check();
            RequireSameWindow();
            if (lastCheck != null) lastCheck();
            SendAll(inputs);
        }

        private static void SendAll(INPUT[] inputs) {
            if (SendInput((uint)inputs.Length, inputs, Marshal.SizeOf(typeof(INPUT))) != inputs.Length) {
                throw new SwitchStopException("input_blocked", "系统拦截了操作，已停止");
            }
        }

        private static INPUT Key(ushort vk, ushort scan, bool up) {
            return new INPUT {
                type = INPUT_KEYBOARD,
                ki = new KEYBDINPUT { wVk = vk, wScan = scan, dwFlags = up ? KEYEVENTF_KEYUP : 0 }
            };
        }

        private static INPUT Mouse(int dx, int dy, uint flags) {
            return new INPUT { type = INPUT_MOUSE, mi = new MOUSEINPUT { dx = dx, dy = dy, dwFlags = flags } };
        }
    }
}
