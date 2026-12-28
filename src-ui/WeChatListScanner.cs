using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0: where the complete rows of the chat list are, in pixels of the window picture. Measured on
    /// Weixin 4.2.1.56: the first row starts 80 logical pixels below the client area's top and every row is
    /// 65 high. After half a row was scrolled the avatars tell where rows begin. Pure picture reading.
    /// </summary>
    internal sealed class WeChatListLayout {
        internal const double FirstRowDip = 80.0, RowDip = 65.0;
        private const double DefaultLeftDip = 66.0, DefaultRightDip = 272.7;
        internal const int MaxRows = 12;
        /// <summary>A row cut by at most this many pixels is still a complete one.</summary>
        private const int CutPx = 2;
        private const int InkStep = 14;

        internal int Left, Right;
        /// <summary>Distance from the top of the list to the first row that begins inside it.</summary>
        internal double Phase;
        internal List<Rectangle> Rows = new List<Rectangle>();

        /// <summary>`client` is the client area inside the picture. Null when no regular list was seen.</summary>
        internal static WeChatListLayout Find(Bitmap image, double scale, Rectangle client) {
            double row = RowDip * scale;
            int top = client.Top + (int)Math.Round(FirstRowDip * scale), bottom = Math.Min(client.Bottom, image.Height);
            if (bottom - top < row) return null;
            var found = new WeChatListLayout {
                Left = Border(image, client, top, bottom, 50, 90, DefaultLeftDip, scale),
                Right = Border(image, client, top, bottom, 180, 480, DefaultRightDip, scale)
            };
            if (found.Right > image.Width || found.Right - found.Left < 90 * scale) return null;

            int stride;
            var area = new Rectangle(found.Left, top, found.Right - found.Left, bottom - top);
            byte[] p = WeChatVision.Pixels(image, area, out stride);
            var avatars = InkOf(p, stride, area.Height, (int)(5 * scale), (int)(16 * scale), (int)(46 * scale));
            double? phase = PhaseOf(avatars, row, scale);
            if (phase == null) return null;
            found.Phase = phase.Value;
            var texts = InkOf(p, stride, area.Height, (int)(5 * scale), (int)(62 * scale), area.Width - (int)(8 * scale));
            for (double y = phase.Value > row - CutPx ? phase.Value - row : phase.Value; y + row <= area.Height + CutPx && found.Rows.Count < MaxRows; y += row) {
                int from = Math.Max(0, (int)Math.Round(y)), to = Math.Min(area.Height, (int)Math.Round(y + row));
                if (Average(avatars, from, to) + Average(texts, from, to) < 0.05) break;
                found.Rows.Add(Rectangle.FromLTRB(area.Left, top + from, area.Right, top + to));
            }
            return found.Rows.Count == 0 ? null : found;
        }

        private static int Border(Bitmap image, Rectangle client, int top, int bottom, double fromDip, double toDip, double usualDip, double scale) {
            int from = client.Left + (int)(fromDip * scale), to = Math.Min(image.Width, client.Left + (int)(toDip * scale)), middle = (top + bottom) / 2;
            var edges = to - from < 8 ? new List<int>()
                : WeChatVision.VerticalEdges(image, Rectangle.FromLTRB(from, top, to, middle), Rectangle.FromLTRB(from, middle, to, bottom));
            return edges.Count > 0 ? edges[0] : client.Left + (int)Math.Round(usualDip * scale);
        }

        /// <summary>Per line: share of the pixels in [from, to) that differ from the row's own background at `paper`.</summary>
        private static double[] InkOf(byte[] p, int stride, int height, int paper, int from, int to) {
            var ink = new double[height];
            for (int y = 0; y < height; y++) {
                int b = y * stride + paper * 4, hits = 0, seen = 0;
                for (int x = from; x < to; x += 2, seen++) {
                    int a = y * stride + x * 4;
                    if (Math.Abs(p[a] - p[b]) > InkStep || Math.Abs(p[a + 1] - p[b + 1]) > InkStep || Math.Abs(p[a + 2] - p[b + 2]) > InkStep) hits++;
                }
                ink[y] = hits / (double)Math.Max(1, seen);
            }
            return ink;
        }

        private static double Average(double[] values, int from, int to) {
            double sum = 0;
            for (int i = from; i < to; i++) sum += values[i];
            return sum / Math.Max(1, to - from);
        }

        /// <summary>
        /// All rows laid over each other: the avatars form one block, and the middle of the gap between two
        /// blocks is where a row begins. Null when the column does not repeat every row height.
        /// </summary>
        internal static double? PhaseOf(double[] avatars, double row, double scale) {
            int n = (int)Math.Round(row * 2);
            var sum = new double[n];
            var count = new int[n];
            for (int y = 0; y < avatars.Length; y++) {
                int slot = (int)((y + 0.5) % row * n / row) % n;
                sum[slot] += avatars[y];
                count[slot]++;
            }
            var folded = sum.Select((s, i) => count[i] == 0 ? -1 : s / count[i]).ToArray();
            for (int i = 0; i < n; i++) if (folded[i] < 0) folded[i] = folded[(i + n - 1) % n];
            double max = folded.Max();
            if (max < 0.15) return null;
            int best = 0, start = 0;
            for (int i = 0; i < n; i++) {
                int run = 0;
                while (run < n && folded[(i + run) % n] < max * 0.5) run++;
                if (run > best) {
                    best = run;
                    start = i;
                }
            }
            double gap = best * row / n;
            if (gap < 12 * scale || gap > 45 * scale) return null;
            double phase = (start + best / 2.0) * row / n % row;
            return phase <= CutPx || phase >= row - CutPx ? 0 : phase;
        }
    }

    /// <summary>What the list actions may do to WeChat: look, turn the wheel over the list, click one row.</summary>
    internal static class WeChatListScanner {
        private const int Polls = 5, PollMs = 120;

        /// <summary>Numbers for the rows on the screen right now.</summary>
        internal static NumberLayer Read(IntPtr main, SwitchStep step) {
            return ReadOn(new WeChatLiveSurface(main, step, false), main);
        }

        private static NumberLayer ReadOn(WeChatLiveSurface surface, IntPtr main) {
            var list = Look(surface, main);
            var r = surface.Rect;
            return new NumberLayer {
                Window = main, Rect = r, Scale = AppWindowBridge.DpiScale(main), IsWeChatList = true,
                Marks = list.Rows.Select((row, i) => new NumberMark { Number = i + 1, Place = new Rectangle(r.Left + row.X, r.Top + row.Y, row.Width, row.Height) }).ToList()
            };
        }

        private static WeChatListLayout Look(WeChatLiveSurface surface, IntPtr main) {
            using (var image = surface.CaptureMain()) {
                var list = WeChatListLayout.Find(image, AppWindowBridge.DpiScale(main), AppWindowBridge.ClientInWindow(main, surface.Rect));
                if (list == null) throw new SwitchStopException("no_list", "没有看清微信左侧聊天列表，请先切到「聊天」页");
                return list;
            }
        }

        /// <summary>Scrolls the list with posted wheel turns only, so the mouse stays and the open chat is not touched.</summary>
        internal static NumberLayer Scroll(IntPtr main, string direction, SwitchStep step) {
            if (Array.IndexOf(WeChatChatActions.Directions, direction) < 0) throw new SwitchStopException("failed", "不支持的列表操作");
            var surface = new WeChatLiveSurface(main, step, false);
            var list = Look(surface, main);
            var area = Rectangle.FromLTRB(list.Left, list.Rows[0].Top, list.Right, list.Rows[list.Rows.Count - 1].Bottom);
            bool moved = new WheelScroll {
                Window = main, Rect = surface.Rect, Step = step,
                At = new Point((area.Left + area.Right) / 2, (area.Top + area.Bottom) / 2), Watched = area,
                PageNotches = PageNotches(list.Rows.Count), EdgeNotches = 40, EdgeBursts = 10, UntilStill = true, PostedOnly = true,
                Capture = surface.CaptureMain
            }.Run(direction);
            step.Finish(moved ? "ok" : "at_boundary", "列表" + WeChatChatActions.ScrollReceipt(direction, moved, ""));
            return ReadOn(surface, main);
        }

        /// <summary>5 to 6 rows; one more notch when the window shows a full dozen.</summary>
        internal static int PageNotches(int rows) { return rows >= WeChatListLayout.MaxRows ? 7 : 6; }

        /// <summary>
        /// Opens the n-th complete row as the list is right now. When numbers are shown and the list moved since,
        /// nothing is clicked: the user meant the row that carried the number.
        /// </summary>
        internal static NumberLayer Open(IntPtr main, int number, NumberLayer shown, SwitchStep step) {
            var surface = new WeChatLiveSurface(main, step, false);
            var now = ReadOn(surface, main);
            var row = now.Find(number);
            if (row == null) throw new SwitchStopException("no_such_row", "当前只看到 " + now.Marks.Count + " 个聊天");
            var before = shown == null || !shown.IsWeChatList ? null : shown.Find(number);
            if (before != null && !VisualNumberOverlay.SamePlace(before.Place, row.Place)) {
                step.Finish("list_moved", "列表刚动过，编号已更新，请再说一次");
                return now;
            }
            var r = surface.Rect;
            double width = r.Right - r.Left, height = r.Bottom - r.Top;
            var chat = Rectangle.FromLTRB(row.Place.Right - r.Left, 0, (int)width, (int)height);
            using (var old = surface.CaptureMain()) {
                surface.Click(new ScreenLine { X = (row.Place.X - r.Left + row.Place.Width / 2.0) / width, Y = (row.Place.Y - r.Top + row.Place.Height / 2.0) / height });
                bool changed = false;
                for (int i = 0; i < Polls && !changed; i++) {
                    surface.Pause(PollMs);
                    using (var after = surface.CaptureMain()) changed = WheelScroll.ChangedShare(old, after, chat) >= 0.004;
                }
                step.Finish("ok", changed ? "已打开第 " + number + " 个聊天" : "第 " + number + " 个聊天已经打开");
            }
            return shown == null ? null : now;
        }
    }
}
