using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Drawing.Text;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;
using System.Windows.Automation;
using System.Windows.Threading;
using Forms = System.Windows.Forms;

namespace OrcaVoiceV5 {
    /// <summary>One numbered thing on the screen, in screen pixels. `Element` is null for WeChat rows.</summary>
    internal sealed class NumberMark {
        internal int Number;
        internal Rectangle Place;
        /// <summary>As it was when the number was given. Never logged.</summary>
        internal string Name = "";
        internal AutomationElement Element;
    }

    /// <summary>All numbers that belong to one window as it was when it was read.</summary>
    internal sealed class NumberLayer {
        internal IntPtr Window;
        internal AppWindowBridge.RECT Rect;
        internal double Scale = 1;
        internal bool IsWeChatList;
        /// <summary>Tabs of the browser, or open documents of WPS.</summary>
        internal bool IsTabs, IsDocuments;
        /// <summary>Things inside a web page, asked for with 「网页标号」.</summary>
        internal bool IsPage;
        /// <summary>`Environment.TickCount` when it was drawn; 0 when it never was.</summary>
        internal int ShownAt;

        /// <summary>Numbers that are there without being asked for.</summary>
        internal bool IsStanding { get { return IsWeChatList || IsTabs || IsDocuments; } }

        /// <summary>Drawn a moment ago: whoever said a number meant the one that was there before.</summary>
        internal bool IsTooNew(int now) { return ShownAt != 0 && unchecked((uint)(now - ShownAt)) < 1000; }

        internal List<NumberMark> Marks = new List<NumberMark>();

        internal NumberMark Find(int number) { return Marks.Find(m => m.Number == number); }

        /// <summary>The numbers mean something only while this very window is in front at the same place.</summary>
        internal bool WindowUnchanged() {
            AppWindowBridge.RECT now;
            return AppWindowBridge.Foreground() == Window && AppWindowBridge.TryGetRect(Window, out now)
                && now.Left == Rect.Left && now.Top == Rect.Top && now.Right == Rect.Right && now.Bottom == Rect.Bottom;
        }
    }

    /// <summary>
    /// v7.0: small numbers drawn over another window. The layer takes no focus and no click, and it goes
    /// away by itself when that window moves, scrolls or leaves the front. Show and Clear: UI thread only.
    /// </summary>
    internal sealed class VisualNumberOverlay : Forms.Form {
        [StructLayout(LayoutKind.Sequential)] private struct POINT { public int X, Y; }
        [StructLayout(LayoutKind.Sequential)] private struct SIZE { public int W, H; }
        [StructLayout(LayoutKind.Sequential, Pack = 1)] private struct BLENDFUNCTION { public byte Op, Flags, Alpha, Format; }

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool UpdateLayeredWindow(IntPtr hWnd, IntPtr dst, ref POINT at, ref SIZE size, IntPtr src, ref POINT from, int key, ref BLENDFUNCTION blend, uint flags);
        [DllImport("user32.dll")] private static extern IntPtr GetDC(IntPtr hWnd);
        [DllImport("user32.dll")] private static extern int ReleaseDC(IntPtr hWnd, IntPtr dc);
        [DllImport("gdi32.dll")] private static extern IntPtr CreateCompatibleDC(IntPtr dc);
        [DllImport("gdi32.dll")] private static extern IntPtr SelectObject(IntPtr dc, IntPtr obj);
        [DllImport("gdi32.dll")] private static extern bool DeleteDC(IntPtr dc);
        [DllImport("gdi32.dll")] private static extern bool DeleteObject(IntPtr obj);

        internal const int WS_EX_TOPMOST = 0x8, WS_EX_TRANSPARENT = 0x20, WS_EX_TOOLWINDOW = 0x80, WS_EX_LAYERED = 0x80000, WS_EX_NOACTIVATE = 0x8000000;
        private const uint ULW_ALPHA = 2;
        private const int WatchMs = 200;
        private const int MovedPx = 3;

        private static VisualNumberOverlay _window;
        private static NumberLayer _current;

        /// <summary>What is on the screen right now, or null. Safe on any thread.</summary>
        internal static NumberLayer Current { get { return Volatile.Read(ref _current); } }

        private VisualNumberOverlay() {
            FormBorderStyle = Forms.FormBorderStyle.None;
            ShowInTaskbar = false;
            StartPosition = Forms.FormStartPosition.Manual;
        }

        protected override bool ShowWithoutActivation { get { return true; } }

        protected override Forms.CreateParams CreateParams {
            get {
                var p = base.CreateParams;
                p.ExStyle |= WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_LAYERED;
                return p;
            }
        }

        /// <summary>Replaces whatever was shown. Nothing is drawn when the window has changed since the reading.</summary>
        internal static void Show(NumberLayer layer) {
            Clear();
            if (layer == null || layer.Marks.Count == 0 || !layer.WindowUnchanged()) return;
            if (_window == null) _window = new VisualNumberOverlay();
            using (var picture = Draw(layer)) _window.Put(picture, layer.Rect.Left, layer.Rect.Top);
            layer.ShownAt = Environment.TickCount == 0 ? 1 : Environment.TickCount;
            Volatile.Write(ref _current, layer);
            var ui = Dispatcher.CurrentDispatcher;
            var watcher = new Thread(() => Watch(layer, ui)) { IsBackground = true, Name = "NumberWatch" };
            watcher.Start();
        }

        internal static void Clear() {
            Volatile.Write(ref _current, null);
            if (_window != null && _window.Visible) _window.Visible = false;
        }

        private static void Watch(NumberLayer layer, Dispatcher ui) {
            while (true) {
                Thread.Sleep(WatchMs);
                if (Current != layer) return;
                if (layer.WindowUnchanged() && !HasScrolled(layer)) continue;
                ui.BeginInvoke(new Action(() => { if (Current == layer) Clear(); }));
                return;
            }
        }

        /// <summary>One element in the middle stands for all: when it moved, the page scrolled or changed.</summary>
        private static bool HasScrolled(NumberLayer layer) {
            var mark = layer.Marks[layer.Marks.Count / 2];
            return mark.Element != null && !StillThere(mark);
        }

        internal static bool StillThere(NumberMark mark) {
            // No answer in time is no proof that it moved.
            string verdict = WeChatLiveSurface.RunLimited(() => {
                try {
                    return SamePlace(mark.Place, ToPixels(mark.Element.Current.BoundingRectangle)) ? "same" : "moved";
                } catch (ElementNotAvailableException) {
                    return "moved";
                }
            }, 400);
            return verdict != "moved";
        }

        /// <summary>
        /// Right before a click: the same place and the same name, and an answer in time. A page can turn the
        /// very same button into 「发送」.
        /// </summary>
        internal static bool IsUntouched(NumberMark mark) {
            if (mark.Element == null) return false;
            return WeChatLiveSurface.RunLimited(() => {
                try {
                    var now = mark.Element.Current;
                    return now.IsEnabled && !now.IsOffscreen && IsSame(mark, ToPixels(now.BoundingRectangle), now.Name) ? "same" : "changed";
                } catch (ElementNotAvailableException) {
                    return "changed";
                }
            }, 400) == "same";
        }

        internal static bool IsSame(NumberMark mark, Rectangle place, string name) {
            return SamePlace(mark.Place, place) && string.Equals(mark.Name, name ?? "", StringComparison.Ordinal);
        }

        internal static Rectangle ToPixels(System.Windows.Rect r) {
            return r.IsEmpty ? Rectangle.Empty : new Rectangle((int)Math.Round(r.X), (int)Math.Round(r.Y), (int)Math.Round(r.Width), (int)Math.Round(r.Height));
        }

        internal static bool SamePlace(Rectangle a, Rectangle b) {
            return Math.Abs(a.X - b.X) <= MovedPx && Math.Abs(a.Y - b.Y) <= MovedPx && Math.Abs(a.Right - b.Right) <= MovedPx && Math.Abs(a.Bottom - b.Bottom) <= MovedPx;
        }

        /// <summary>The badges on a transparent picture of the window's size.</summary>
        internal static Bitmap Draw(NumberLayer layer) {
            int width = Math.Max(1, layer.Rect.Right - layer.Rect.Left), height = Math.Max(1, layer.Rect.Bottom - layer.Rect.Top);
            var picture = new Bitmap(width, height, PixelFormat.Format32bppPArgb);
            float k = (float)layer.Scale;
            using (var g = Graphics.FromImage(picture))
            using (var font = new Font("Segoe UI", 11.5f * k, FontStyle.Bold, GraphicsUnit.Pixel))
            using (var fill = new SolidBrush(Color.FromArgb(235, 0, 113, 227)))
            using (var edge = new Pen(Color.FromArgb(235, 255, 255, 255), Math.Max(1, k)))
            using (var center = new StringFormat { Alignment = StringAlignment.Center, LineAlignment = StringAlignment.Center }) {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.TextRenderingHint = TextRenderingHint.AntiAliasGridFit;
                foreach (var mark in layer.Marks) {
                    var badge = BadgeOf(mark, layer);
                    using (var shape = Rounded(badge, 5 * k)) {
                        g.FillPath(fill, shape);
                        g.DrawPath(edge, shape);
                    }
                    g.DrawString(mark.Number.ToString(), font, Brushes.White, badge, center);
                }
            }
            return picture;
        }

        /// <summary>At the left edge of the thing it names, inside the window, relative to the window.</summary>
        internal static RectangleF BadgeOf(NumberMark mark, NumberLayer layer) {
            float k = (float)layer.Scale, w = (mark.Number > 9 ? 24 : 18) * k, h = 17 * k;
            float x = mark.Place.X - layer.Rect.Left + (layer.IsWeChatList ? 2 * k : -w / 3);
            float y = mark.Place.Y - layer.Rect.Top + (layer.IsWeChatList ? (mark.Place.Height - h) / 2 : -h / 3);
            x = Math.Max(1, Math.Min(x, layer.Rect.Right - layer.Rect.Left - w - 2));
            y = Math.Max(1, Math.Min(y, layer.Rect.Bottom - layer.Rect.Top - h - 2));
            return new RectangleF(x, y, w, h);
        }

        private static GraphicsPath Rounded(RectangleF r, float radius) {
            var path = new GraphicsPath();
            float d = radius * 2;
            path.AddArc(r.X, r.Y, d, d, 180, 90);
            path.AddArc(r.Right - d, r.Y, d, d, 270, 90);
            path.AddArc(r.Right - d, r.Bottom - d, d, d, 0, 90);
            path.AddArc(r.X, r.Bottom - d, d, d, 90, 90);
            path.CloseFigure();
            return path;
        }

        private void Put(Bitmap picture, int x, int y) {
            if (!Visible) Visible = true;
            IntPtr screen = GetDC(IntPtr.Zero), memory = CreateCompatibleDC(screen);
            IntPtr bits = picture.GetHbitmap(Color.FromArgb(0));
            IntPtr old = SelectObject(memory, bits);
            try {
                var at = new POINT { X = x, Y = y };
                var from = new POINT();
                var size = new SIZE { W = picture.Width, H = picture.Height };
                var blend = new BLENDFUNCTION { Alpha = 255, Format = 1 };
                if (!UpdateLayeredWindow(Handle, screen, ref at, ref size, memory, ref from, 0, ref blend, ULW_ALPHA)) {
                    UiLogger.Warn("Numbers", "layer not drawn, error=" + Marshal.GetLastWin32Error());
                }
            } finally {
                SelectObject(memory, old);
                DeleteObject(bits);
                DeleteDC(memory);
                ReleaseDC(IntPtr.Zero, screen);
            }
        }
    }
}
