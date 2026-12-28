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

        internal Rectangle Send;
        internal int ChatLeft, ChatRight, HeaderBottom, InputTop, PageNotches;
        internal Point Focus, Scroll;
        internal Rectangle History { get { return Rectangle.FromLTRB(ChatLeft, HeaderBottom, ChatRight, InputTop); } }

        /// <summary>Null unless exactly one send button was found and every distance is safe.</summary>
        internal static WeChatChatLayout Find(Bitmap image, double dpiScale) {
            var send = FindSend(image, dpiScale);
            if (send == null) return null;
            double k = dpiScale / MeasuredScale;
            var top = WeChatVision.ReadBoth(image, new RectangleF(0.03f, 0, 0.39f, 0.15f));
            var box = WeChatSearchLogic.FindSearchBox(top);
            if (box != null) WeChatSearchLogic.Merge(top, WeChatVision.Read(image, new RectangleF(0.22f, 0, 0.68f, 0.14f), false));
            var row = box == null ? new List<ScreenLine>() : TitleRow(top, box);
            double from = Math.Max(240 * k, box == null ? 0 : (box.X + 3 * box.W) * image.Width);
            var left = ChooseLeft(row, FindBorders(image, send.Value, from, k), image.Width, k);
            return left == null ? null : From(send.Value, left.Value, image.Width, image.Height, dpiScale);
        }

        /// <summary>
        /// The one send button, or null when there is none. Several stop the action: a side panel can bring
        /// its own, and either reading may miss one of them, so both readings are always counted together.
        /// </summary>
        internal static Rectangle? FindSend(Bitmap image, double dpiScale) {
            var region = new RectangleF(0.2f, 0.7f, 0.8f, 0.3f);
            // The idle button is pale green on light grey, so it is turned into black ink first. The active one
            // is white on green, which the ordinary reading handles.
            var send = PickSend(Readings(image, region), image.Width, image.Height, dpiScale);
            if (send != null) return send;
            // A lone pale label is sometimes lost in a large empty area, so the bottom strip is read once more
            // in overlapping pieces.
            double k = dpiScale / MeasuredScale;
            float strip = (float)Math.Min(0.3, 100 * k / image.Height), piece = (float)(700 * k / image.Width), step = (float)(500 * k / image.Width);
            var lines = new List<ScreenLine>();
            for (float x = 0.2f; x < 1; x += step) {
                lines.AddRange(WeChatVision.ReadInk(image, new RectangleF(x, 1 - strip, Math.Min(piece, 1 - x), strip)));
                if (x + piece >= 1) break;
            }
            return PickSend(lines, image.Width, image.Height, dpiScale);
        }

        /// <summary>
        /// Kept apart, unlike ReadBoth: merging would put the text 「O发送」 of one reading on the box of the
        /// icon alone from another, and the button would seem to end 78 pixels too far left.
        /// </summary>
        private static List<ScreenLine> Readings(Bitmap image, RectangleF region) {
            return WeChatVision.ReadInk(image, region).Concat(WeChatVision.Read(image, region, false))
                .Concat(WeChatVision.Read(image, region, true)).ToList();
        }

        internal static Rectangle? PickSend(IEnumerable<ScreenLine> lines, int width, int height, double dpiScale) {
            double k = dpiScale / MeasuredScale;
            var hits = lines.Where(l => l.X > 0.2 && l.Y > 0.7 && l.Bottom * height >= height - 90 * k && l.Texts.Any(IsSendLabel)).ToList();
            var buttons = new List<Rectangle>();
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

        internal static WeChatChatLayout From(Rectangle send, double? chatLeft, int width, int height, double dpiScale) {
            double k = dpiScale / MeasuredScale;
            double lowest = 240 * k, highest = send.X - 180 * k;
            // A border that was seen but does not fit is never replaced by a guess: the click would land in the chat list.
            if (chatLeft < lowest) return null;
            double left = chatLeft ?? Math.Max(lowest, Math.Min(Math.Min(412 * k, width * 0.26), highest));
            var c = new WeChatChatLayout {
                Send = send,
                ChatLeft = (int)Math.Round(left),
                ChatRight = (int)Math.Min(width, Math.Round(send.Right + 48 * k)),
                HeaderBottom = (int)Math.Round(112 * k),
                InputTop = (int)Math.Round(send.Y - 167 * k)
            };
            double x = Math.Min(Math.Max(c.ChatLeft + 90 * k, c.ChatLeft + 48 * k), send.X - MinSideGap);
            c.Focus = new Point((int)x, (int)Math.Floor(send.Y - Math.Max(MinUpperGap, 101 * k)));
            c.Scroll = new Point((c.ChatLeft + c.ChatRight) / 2, (c.HeaderBottom + c.InputTop) / 2);
            c.PageNotches = Math.Max(4, Math.Min(9, (int)Math.Round((c.InputTop - c.HeaderBottom) * 0.85 / (130 * k))));
            return c.IsSafe(k, height) ? c : null;
        }

        /// <summary>Checked on the final numbers, so no change to the formulas above can bring a click near the button.</summary>
        private bool IsSafe(double k, int height) {
            return ChatRight - ChatLeft >= MinChatWidth
                && Send.X - Focus.X >= MinSideGap && Send.Y - Focus.Y >= MinUpperGap
                && Focus.X >= ChatLeft + 48 * k - 1 && Focus.Y > InputTop && Focus.Y < height
                && InputTop - HeaderBottom >= 100 * k;
        }

        internal bool SamePlace(Rectangle send) {
            return Math.Abs(send.X - Send.X) <= 3 && Math.Abs(send.Y - Send.Y) <= 3 && Math.Abs(send.Right - Send.Right) <= 3;
        }
    }
}
