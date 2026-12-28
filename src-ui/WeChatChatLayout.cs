using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.3.1: where the message area and the input box of the open chat are, in pixels of the WeChat window.
    /// Everything hangs on the send button at the lower right of the chat pane, because a side panel may sit
    /// right of it and the window width says nothing. Distances were measured at 150% and scale with the DPI.
    /// Pure geometry and reading: nothing here can touch the window.
    /// </summary>
    internal sealed class WeChatChatLayout {
        private const double MeasuredScale = 1.5;
        private const int MinSideGap = 80, MinUpperGap = 60, MinChatWidth = 200;
        private const string ButtonText = "发送";
        /// <summary>What the icon in front of the button text is read as, besides Latin letters and digits.</summary>
        private const string IconReadings = "〇口回囗日曰";
        /// <summary>What the plus button in its round frame is read as, besides letters, digits and signs.</summary>
        private const string PlusReadings = "十〇口回囗日曰田由申中";

        /// <summary>What a click has to hit.</summary>
        internal Rectangle Send;
        /// <summary>Where the pale label is, or would be: all distances were measured from there.</summary>
        internal Rectangle Anchor;
        internal int ChatLeft, ChatRight, HeaderBottom, InputTop, PageNotches;
        internal Point Focus, Scroll;
        internal Rectangle History { get { return Rectangle.FromLTRB(ChatLeft, HeaderBottom, ChatRight, InputTop); } }

        /// <summary>Null unless exactly one send button was found and every distance is safe.</summary>
        internal static WeChatChatLayout Find(Bitmap image, double dpiScale) {
            bool pill;
            var send = FindSend(image, dpiScale, out pill);
            if (send == null) return null;
            double k = dpiScale / MeasuredScale;
            var anchor = pill ? LabelOf(send.Value, k) : send.Value;
            var top = WeChatVision.ReadBoth(image, new RectangleF(0.03f, 0, 0.39f, 0.15f));
            var box = WeChatSearchLogic.FindSearchBox(top);
            if (box != null) WeChatSearchLogic.Merge(top, WeChatVision.Read(image, new RectangleF(0.22f, 0, 0.68f, 0.14f), false));
            var row = box == null ? new List<ScreenLine>() : TitleRow(top, box);
            double from = Math.Max(240 * k, box == null ? 0 : (box.X + 3 * box.W) * image.Width);
            var left = ChooseLeft(row, FindBorders(image, anchor, from, k), image.Width, k);
            return left == null ? null : From(send.Value, left.Value, image.Width, image.Height, dpiScale, pill);
        }

        /// <summary>
        /// The place of the pale label in the same chat. Measured at 150%: label 943,1028 to 1045,1055, pill
        /// 973,1016 to 1045,1056. The right edge is shared, so the layout does not move when text is typed.
        /// </summary>
        private static Rectangle LabelOf(Rectangle pill, double k) {
            int w = (int)Math.Round(102 * k), h = (int)Math.Round(27 * k);
            return new Rectangle(pill.Right - w, pill.Y + (int)Math.Round(12 * k), w, h);
        }

        /// <summary>
        /// The one send button, or null when there is none. Several stop the action: a side panel can bring
        /// its own, and either reading may miss one of them, so both readings are always counted together.
        /// </summary>
        internal static Rectangle? FindSend(Bitmap image, double dpiScale) {
            bool pill;
            return FindSend(image, dpiScale, out pill);
        }

        /// <summary>`pill` tells that it is the bright button, whose thin white label is often misread.</summary>
        private static Rectangle? FindSend(Bitmap image, double dpiScale, out bool pill) {
            var pills = FindPills(image, dpiScale);
            pill = pills.Count > 0;
            var region = new RectangleF(0.2f, 0.7f, 0.8f, 0.3f);
            // The idle button is pale green on light grey, so it is turned into black ink first. The active one
            // is found by its colour; the readings then only look for a second button.
            var send = PickSend(Readings(image, region), image.Width, image.Height, dpiScale, pills);
            if (send != null && !pill) return send;
            // A lone pale label is sometimes lost in a large empty area, so the bottom strip is read once more
            // in overlapping pieces.
            double k = dpiScale / MeasuredScale;
            float strip = (float)Math.Min(0.3, 100 * k / image.Height), piece = (float)(700 * k / image.Width), step = (float)(500 * k / image.Width);
            var lines = new List<ScreenLine>();
            for (float x = 0.2f; x < 1; x += step) {
                lines.AddRange(WeChatVision.ReadInk(image, new RectangleF(x, 1 - strip, Math.Min(piece, 1 - x), strip)));
                if (x + piece >= 1) break;
            }
            return PickSend(lines, image.Width, image.Height, dpiScale, pills);
        }

        /// <summary>
        /// The filled green, from the edge #00B96F over #07C160 to #50CF9C in the middle. The limit on red keeps
        /// out the light green of message bubbles, #95EC69.
        /// </summary>
        internal static bool IsButtonGreen(int r, int g, int b) {
            return g > r + 40 && g > b + 20 && g > 140 && r <= 120;
        }

        /// <summary>
        /// Every bright send button: a connected green area of its size with a white label, wholly inside the
        /// bottom strip that holds the button row and right of anything the chat list can show.
        /// </summary>
        private static List<Rectangle> FindPills(Bitmap image, double dpiScale) {
            double k = dpiScale / MeasuredScale;
            int left = (int)Math.Max(image.Width * 0.2, 420 * k), top = (int)Math.Max(0, image.Height - Math.Round(115 * k));
            var strip = Rectangle.FromLTRB(left, top, image.Width, image.Height - 6);
            var found = new List<Rectangle>();
            if (strip.Width <= 0 || strip.Height <= 0) return found;
            int stride, w = strip.Width, h = strip.Height;
            byte[] p = WeChatVision.Pixels(image, strip, out stride);
            var green = new bool[w * h];
            var seen = new bool[w * h];
            for (int i = 0; i < green.Length; i++) green[i] = IsButtonGreen(p[i * 4 + 2], p[i * 4 + 1], p[i * 4]);
            var open = new Stack<int>();
            for (int start = 0; start < green.Length; start++) {
                if (!green[start] || seen[start]) continue;
                int x0 = w, y0 = h, x1 = -1, y1 = -1;
                seen[start] = true;
                open.Push(start);
                while (open.Count > 0) {
                    int at = open.Pop(), x = at % w, y = at / w;
                    x0 = Math.Min(x0, x); x1 = Math.Max(x1, x); y0 = Math.Min(y0, y); y1 = Math.Max(y1, y);
                    if (x > 0) Visit(at - 1, green, seen, open);
                    if (x < w - 1) Visit(at + 1, green, seen, open);
                    if (y > 0) Visit(at - w, green, seen, open);
                    if (y < h - 1) Visit(at + w, green, seen, open);
                }
                // Cut off by the strip: part of something larger, whose real size is unknown.
                if (x0 == 0 || y0 == 0 || x1 == w - 1 || y1 == h - 1) continue;
                var box = Rectangle.FromLTRB(x0, y0, x1 + 1, y1 + 1);
                double wide = box.Width / dpiScale, high = box.Height / dpiScale;
                if (wide < 36 || wide > 95 || high < 18 || high > 36 || !IsFilledWithLabel(p, green, w, box, k)) continue;
                box.Offset(strip.Location);
                found.Add(box);
            }
            return found;
        }

        private static void Visit(int at, bool[] green, bool[] seen, Stack<int> open) {
            if (!green[at] || seen[at]) return;
            seen[at] = true;
            open.Push(at);
        }

        private static bool IsFilledWithLabel(byte[] p, bool[] green, int width, Rectangle box, double k) {
            int filled = 0, white = 0, rim = (int)Math.Ceiling(4 * k);
            for (int y = box.Top; y < box.Bottom; y++) {
                for (int x = box.Left; x < box.Right; x++) {
                    int i = y * width + x;
                    if (green[i]) filled++;
                    // The corners show the light background, so only the inside can hold a label.
                    else if (x >= box.Left + rim && x < box.Right - rim && y >= box.Top + rim && y < box.Bottom - rim
                        && p[i * 4 + 2] > 170 && p[i * 4 + 1] > 190 && p[i * 4] > 170) white++;
                }
            }
            return filled >= box.Width * box.Height * 0.5 && white >= Math.Max(4, 8 * k * k);
        }

        /// <summary>
        /// Kept apart, unlike ReadBoth: merging would put the text 「O发送」 of one reading on the box of the
        /// icon alone from another, and the button would seem to end 78 pixels too far left.
        /// </summary>
        private static List<ScreenLine> Readings(Bitmap image, RectangleF region) {
            return WeChatVision.ReadInk(image, region).Concat(WeChatVision.Read(image, region, false))
                .Concat(WeChatVision.Read(image, region, true)).ToList();
        }

        /// <summary>`pills` are buttons already found by colour; a label read inside one is the same button.</summary>
        internal static Rectangle? PickSend(IEnumerable<ScreenLine> lines, int width, int height, double dpiScale, IEnumerable<Rectangle> pills = null) {
            double k = dpiScale / MeasuredScale;
            var hits = lines.Where(l => l.X > 0.2 && l.Y > 0.7 && l.Bottom * height >= height - 90 * k && l.Texts.Any(IsSendLabel)).ToList();
            var buttons = pills == null ? new List<Rectangle>() : pills.ToList();
            foreach (var h in hits) {
                // The icon is sometimes read on its own; the button starts where the icon does.
                double left = Math.Min(h.X * width, h.Right * width - 102 * k);
                var r = Rectangle.FromLTRB((int)Math.Round(left), (int)Math.Round(h.Y * height), (int)Math.Round(h.Right * width), (int)Math.Round(h.Bottom * height));
                // The same button in another reading.
                if (!buttons.Any(b => b.IntersectsWith(r))) buttons.Add(r);
            }
            if (buttons.Count > 1) throw new SwitchStopException("two_send_buttons", "识别到不止一个「发送」按钮，已停止");
            return buttons.Count == 0 ? (Rectangle?)null : buttons[0];
        }

        /// <summary>
        /// Left edge of the chat that owns the button, or null when the button is not in the chat itself.
        /// `row` is the text right of the search box on its line, `borders` are the lines running down the
        /// whole window between the search box and the right edge of the button, both from left to right.
        /// </summary>
        internal static double? ChooseLeft(IList<ScreenLine> row, IList<int> borders, int width, double k) {
            if (borders.Count == 0) {
                var title = row.FirstOrDefault(IsTitle);
                return title == null ? Math.Min(412 * k, width * 0.26) : title.X * width - 24 * k;
            }
            // The last border before the button. The chat list ends there with its plus button, so anything
            // further left than that, or a whole chat between two borders, means a side panel.
            int border = borders[borders.Count - 1];
            if (borders.Any(b => border - b >= MinChatWidth * k)) return null;
            if (row.Any(l => border - l.Right * width > 60 * k)) return null;
            return border;
        }

        /// <summary>Borders seen both beside the messages and beside the input area.</summary>
        private static List<int> FindBorders(Bitmap image, Rectangle send, double from, double k) {
            int gap = (int)(10 * k), left = (int)from, header = (int)(112 * k), input = (int)(send.Y - 167 * k);
            var found = new List<int>();
            foreach (int x in WeChatVision.VerticalEdges(image,
                Rectangle.FromLTRB(left, header + gap, send.Right, input - gap),
                Rectangle.FromLTRB(left, input + gap, send.Right, image.Height - gap))) {
                if (found.Count == 0 || x - found[found.Count - 1] > 24 * k) found.Add(x);
            }
            return found;
        }

        /// <summary>The label alone, or behind one misread icon. 「已发送」 and 「不发送」 are ordinary text.</summary>
        internal static bool IsSendLabel(string text) {
            string t = WeChatSearchLogic.Normalize(text);
            if (t.Length > 2 && t.Substring(1).StartsWith(ButtonText, StringComparison.Ordinal)
                && (t[0] < 128 || IconReadings.IndexOf(t[0]) >= 0)) t = t.Substring(1);
            return t == ButtonText || t == ButtonText + "s";
        }

        /// <summary>Everything right of the search box on its line, from left to right.</summary>
        internal static List<ScreenLine> TitleRow(IEnumerable<ScreenLine> top, ScreenLine box) {
            return top.Where(l => l.X >= box.X + 3 * box.W && Math.Abs(l.CenterY - box.CenterY) <= box.H).OrderBy(l => l.X).ToList();
        }

        /// <summary>
        /// False for the round plus button next to the search box, which is read as one letter, digit, sign
        /// or box-like character. A contact may well be called 「李」.
        /// </summary>
        internal static bool IsTitle(ScreenLine line) {
            return line.Texts.Any(t => {
                string n = WeChatSearchLogic.Normalize(t);
                return n.Length > 1 || n.Length == 1 && n[0] >= 0x3400 && n[0] < 0xFF00 && PlusReadings.IndexOf(n[0]) < 0;
            });
        }

        internal static WeChatChatLayout From(Rectangle send, double? chatLeft, int width, int height, double dpiScale, bool pill = false) {
            double k = dpiScale / MeasuredScale;
            var anchor = pill ? LabelOf(send, k) : send;
            double lowest = 240 * k, highest = anchor.X - 180 * k;
            // A border that was seen but does not fit is never replaced by a guess: the click would land in the chat list.
            if (chatLeft < lowest) return null;
            double left = chatLeft ?? Math.Max(lowest, Math.Min(Math.Min(412 * k, width * 0.26), highest));
            var c = new WeChatChatLayout {
                Send = send,
                Anchor = anchor,
                ChatLeft = (int)Math.Round(left),
                ChatRight = (int)Math.Min(width, Math.Round(anchor.Right + 48 * k)),
                HeaderBottom = (int)Math.Round(112 * k),
                InputTop = (int)Math.Round(anchor.Y - 167 * k)
            };
            double x = Math.Min(Math.Max(c.ChatLeft + 90 * k, c.ChatLeft + 48 * k), anchor.X - MinSideGap);
            c.Focus = new Point((int)x, (int)Math.Floor(Math.Min(anchor.Y - Math.Max(MinUpperGap, 101 * k), send.Y - MinUpperGap)));
            c.Scroll = new Point((c.ChatLeft + c.ChatRight) / 2, (c.HeaderBottom + c.InputTop) / 2);
            c.PageNotches = Math.Max(4, Math.Min(9, (int)Math.Round((c.InputTop - c.HeaderBottom) * 0.85 / (130 * k))));
            return c.IsSafe(k, height) ? c : null;
        }

        /// <summary>Checked on the final numbers, so no change to the formulas above can bring a click near the button.</summary>
        private bool IsSafe(double k, int height) {
            return ChatRight - ChatLeft >= MinChatWidth
                && Anchor.X - Focus.X >= MinSideGap && Send.X - Focus.X >= MinSideGap && Send.Y - Focus.Y >= MinUpperGap
                && Focus.X >= ChatLeft + 48 * k - 1 && Focus.Y > InputTop && Focus.Y < height
                && InputTop - HeaderBottom >= 100 * k;
        }

        internal bool SamePlace(Rectangle send) {
            return Math.Abs(send.X - Send.X) <= 3 && Math.Abs(send.Y - Send.Y) <= 3 && Math.Abs(send.Right - Send.Right) <= 3;
        }
    }
}
