using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.Linq;
using System.Runtime.InteropServices;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.3.1: scrolls one window with wheel messages posted to it, without moving the mouse or the focus,
    /// and looks at the window to learn whether anything moved. One real wheel turn is the fallback.
    /// WM_MOUSEWHEEL is the only window message this program posts to another app.
    /// </summary>
    internal sealed class WheelScroll {
        [DllImport("user32.dll", SetLastError = true)] private static extern bool PostMessage(IntPtr hWnd, uint msg, IntPtr wParam, IntPtr lParam);
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out AppWindowBridge.RECT r);

        private const uint WM_MOUSEWHEEL = 0x020A;
        private const int Notch = 120;
        private const int GapMs = 35, SettleMs = 130, SettlePolls = 3;
        /// <summary>Share of sampled pixels; a blinking cursor or a clock stays far below it.</summary>
        private const double MovedShare = 0.004;

        internal IntPtr Window;
        /// <summary>Position of the window when it was measured; it must not move meanwhile.</summary>
        internal AppWindowBridge.RECT Rect;
        /// <summary>Inside the window, in pixels: where the wheel turns and which part is compared.</summary>
        internal Point At;
        internal Rectangle Watched;
        internal int PageNotches;
        /// <summary>Bursts for 「到底部」/「到顶部」. With `UntilStill` they stop as soon as nothing moves.</summary>
        internal int EdgeNotches, EdgeBursts;
        internal bool UntilStill;
        /// <summary>Never falls back to the real wheel, which needs the mouse pointer.</summary>
        internal bool PostedOnly;
        internal Func<Bitmap> Capture;
        internal SwitchStep Step;

        /// <summary>True when the picture changed.</summary>
        internal bool Run(string direction) {
            bool up = direction == "up" || direction == "top", edge = direction == "top" || direction == "bottom";
            int notches = (up ? 1 : -1) * (edge ? EdgeNotches : PageNotches);
            NativeInput.WaitForFreeHands(Step);
            Bitmap before = Look();
            try {
                return Turns(edge ? EdgeBursts : 1, edge && UntilStill,
                    () => Step.WaitUntil(() => false, GapMs), () => Post(notches), () => Moved(ref before),
                    () => !PostedOnly && NativeInput.TurnWheelAt(Window, Rect.Left + At.X, Rect.Top + At.Y, notches * Notch, Step));
            } finally {
                before.Dispose();
            }
        }

        /// <summary>
        /// Posted turns first. When not one of them moved anything, the real wheel gets one try, whatever the
        /// direction: some windows ignore posted messages.
        /// </summary>
        internal static bool Turns(int bursts, bool untilStill, Action pause, Action post, Func<bool> moved, Func<bool> realTurn) {
            for (int i = 0; i < bursts; i++) {
                if (i > 0) pause();
                post();
                if (untilStill && !moved()) {
                    if (i > 0) return true;
                    return realTurn() && moved();
                }
            }
            return untilStill || moved() || realTurn() && moved();
        }

        private Bitmap Look() {
            AppWindowBridge.RECT now;
            Step.Check();
            if (!GetWindowRect(Window, out now) || now.Left != Rect.Left || now.Top != Rect.Top || now.Right != Rect.Right || now.Bottom != Rect.Bottom) {
                throw new SwitchStopException("window_moved", "窗口位置变了，已停止");
            }
            return Capture();
        }

        /// <summary>Waits for the first change. `before` becomes the latest picture.</summary>
        private bool Moved(ref Bitmap before) {
            for (int i = 0; i < SettlePolls; i++) {
                Step.WaitUntil(() => false, SettleMs);
                Bitmap after = Look();
                bool changed = ChangedShare(before, after, Watched) >= MovedShare;
                before.Dispose();
                before = after;
                if (changed) return true;
            }
            return false;
        }

        private void Post(int notches) {
            Step.Check();
            if (!PostMessage(Window, WM_MOUSEWHEEL, WheelParam(notches), PointParam(Rect.Left + At.X, Rect.Top + At.Y))) {
                throw new SwitchStopException("input_blocked", "系统拦截了操作，已停止");
            }
        }

        internal static IntPtr WheelParam(int notches) { return (IntPtr)(notches * Notch << 16); }

        internal static IntPtr PointParam(int x, int y) { return (IntPtr)((y << 16) | (x & 0xFFFF)); }

        /// <summary>Share of every third pixel in every third row whose colour differs clearly.</summary>
        internal static double ChangedShare(Bitmap a, Bitmap b, Rectangle area) {
            area.Intersect(new Rectangle(0, 0, Math.Min(a.Width, b.Width), Math.Min(a.Height, b.Height)));
            if (area.Width <= 0 || area.Height <= 0) return 0;
            int[] x = Samples(a, area), y = Samples(b, area);
            return x.Where((v, i) => Differs(v, y[i])).Count() / (double)x.Length;
        }

        private static bool Differs(int p, int q) {
            return Math.Abs((p & 255) - (q & 255)) > 24 || Math.Abs((p >> 8 & 255) - (q >> 8 & 255)) > 24 || Math.Abs((p >> 16 & 255) - (q >> 16 & 255)) > 24;
        }

        private static int[] Samples(Bitmap bmp, Rectangle area) {
            var data = bmp.LockBits(area, ImageLockMode.ReadOnly, PixelFormat.Format32bppRgb);
            try {
                var row = new int[area.Width];
                var found = new List<int>();
                for (int y = 0; y < area.Height; y += 3) {
                    Marshal.Copy(data.Scan0 + y * data.Stride, row, 0, row.Length);
                    for (int x = 0; x < row.Length; x += 3) found.Add(row[x]);
                }
                return found.ToArray();
            } finally {
                bmp.UnlockBits(data);
            }
        }
    }
}
