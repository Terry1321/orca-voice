using System;
using System.Collections.Generic;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;

namespace OrcaVoiceV5 {
    /// <summary>
    /// The search results of Weixin 4.2 are a separate top-level window of the same process, right below
    /// the search box. A picture of the main window never contains them. Older versions draw them inside
    /// the main window; then nothing is found here. This class only looks, it never touches a window.
    /// </summary>
    internal sealed class WeChatDropdown {
        private delegate bool WindowCallback(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll")] private static extern bool EnumWindows(WindowCallback cb, IntPtr lParam);
        [DllImport("user32.dll")] private static extern bool IsWindowVisible(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern bool IsIconic(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern IntPtr GetWindow(IntPtr hWnd, uint cmd);
        [DllImport("user32.dll")] private static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out AppWindowBridge.RECT r);
        [DllImport("user32.dll", EntryPoint = "GetWindowLongPtrW")] private static extern IntPtr GetWindowLongPtr(IntPtr hWnd, int index);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern int GetClassName(IntPtr hWnd, StringBuilder sb, int max);

        private const uint GW_OWNER = 4;
        private const int GWL_EXSTYLE = -20;
        private const long WS_EX_TOOLWINDOW = 0x80;
        private const int MinWidth = 150, MinHeight = 120;
        /// <summary>Part of the class name of the results window (measured: Qt51514QWindowToolSaveBits).</summary>
        private const string ResultsClass = "ToolSaveBits";

        internal IntPtr Handle;
        internal AppWindowBridge.RECT Rect;

        /// <summary>Best match first. `box` may be null when the search box is unknown.</summary>
        internal static List<WeChatDropdown> Find(IntPtr main, AppWindowBridge.RECT mainRect, ScreenLine box) {
            var found = new List<WeChatDropdown>();
            EnumWindows((h, l) => {
                AppWindowBridge.RECT r;
                if (IsFloating(h, main) && IsWindowVisible(h) && !IsIconic(h) && GetWindowRect(h, out r) && IsBelowBox(r, mainRect, box)) {
                    found.Add(new WeChatDropdown { Handle = h, Rect = r });
                }
                return true;
            }, IntPtr.Zero);
            // Stable sort: windows arrive topmost first.
            return found.OrderBy(d => ClassOf(d.Handle).Contains(ResultsClass) ? 0 : 1).ToList();
        }

        /// <summary>A tool window or a window owned by the main one, of the same process. Never another chat window.</summary>
        private static bool IsFloating(IntPtr h, IntPtr main) {
            if (h == IntPtr.Zero || h == main) return false;
            uint pid, mainPid;
            GetWindowThreadProcessId(h, out pid);
            GetWindowThreadProcessId(main, out mainPid);
            if (pid == 0 || pid != mainPid) return false;
            return GetWindow(h, GW_OWNER) == main || (GetWindowLongPtr(h, GWL_EXSTYLE).ToInt64() & WS_EX_TOOLWINDOW) != 0
                || ClassOf(h).Contains(ResultsClass);
        }

        /// <summary>The results window may take the foreground from the main window.</summary>
        internal static bool IsInFront(IntPtr main) { return IsFloating(GetForegroundWindow(), main); }

        internal bool Unchanged() {
            AppWindowBridge.RECT now;
            return IsWindowVisible(Handle) && GetWindowRect(Handle, out now) && now.Left == Rect.Left && now.Top == Rect.Top
                && now.Right == Rect.Right && now.Bottom == Rect.Bottom;
        }

        /// <summary>Large enough, spans the search box horizontally and starts near its lower edge.</summary>
        internal static bool IsBelowBox(AppWindowBridge.RECT r, AppWindowBridge.RECT main, ScreenLine box) {
            if (r.Right - r.Left < MinWidth || r.Bottom - r.Top < MinHeight) return false;
            double width = main.Right - main.Left, height = main.Bottom - main.Top;
            double left = (r.Left - main.Left) / width, right = (r.Right - main.Left) / width, top = (r.Top - main.Top) / height;
            if (box == null) return left < 0.42 && right > 0.04 && top >= 0 && top <= 0.3;
            return left <= box.CenterX && right >= box.CenterX && top >= box.Y - box.H && top <= box.Bottom + 0.15;
        }

        /// <summary>
        /// From fractions of the results window to fractions of the main window, the unit of every
        /// decision and of Click. The result may exceed 1 when the results reach below the main window.
        /// </summary>
        internal static ScreenLine ToMain(ScreenLine line, AppWindowBridge.RECT from, AppWindowBridge.RECT main) {
            double width = main.Right - main.Left, height = main.Bottom - main.Top;
            double fromWidth = from.Right - from.Left, fromHeight = from.Bottom - from.Top;
            var mapped = new ScreenLine {
                X = (from.Left + line.X * fromWidth - main.Left) / width,
                Y = (from.Top + line.Y * fromHeight - main.Top) / height,
                W = line.W * fromWidth / width,
                H = line.H * fromHeight / height
            };
            foreach (string t in line.Texts) mapped.Text = t;
            return mapped;
        }

        private static string ClassOf(IntPtr h) {
            var sb = new StringBuilder(256);
            GetClassName(h, sb, sb.Capacity);
            return sb.ToString();
        }
    }
}
