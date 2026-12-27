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

        internal Rectangle Send;
        internal int ChatLeft, ChatRight, HeaderBottom, InputTop, PageNotches;
        internal Point Focus, Scroll;
        internal Rectangle History { get { return Rectangle.FromLTRB(ChatLeft, HeaderBottom, ChatRight, InputTop); } }

        /// <summary>Null unless exactly one send button was found and every distance is safe.</summary>
        internal static WeChatChatLayout Find(Bitmap image, double dpiScale) {
            var send = FindSend(image, dpiScale);
            if (send == null) return null;
            var layout = From(send.Value, TitleLeft(image), image.Width, image.Height, dpiScale);
            return layout == null || layout.CrossesDivider(image, dpiScale / MeasuredScale) ? null : layout;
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
        /// A border running down both the messages and the input area between the click point and the button:
        /// the button belongs to a side panel, or the left edge was guessed wrong.
        /// </summary>
        private bool CrossesDivider(Bitmap image, double k) {
            int gap = (int)(10 * k), from = ChatLeft + (int)(48 * k), to = Send.X - (int)(20 * k);
            return WeChatVision.HasVerticalEdge(image,
                Rectangle.FromLTRB(from, HeaderBottom + gap, to, InputTop - gap),
                Rectangle.FromLTRB(from, InputTop + gap, to, image.Height - gap));
        }

        /// <summary>The label alone, or behind one misread icon. 「已发送」 and 「不发送」 are ordinary text.</summary>
        internal static bool IsSendLabel(string text) {
            string t = WeChatSearchLogic.Normalize(text);
            if (t.Length > 2 && t.Substring(1).StartsWith(ButtonText, StringComparison.Ordinal)
                && (t[0] < 128 || IconReadings.IndexOf(t[0]) >= 0)) t = t.Substring(1);
            return t == ButtonText || t == ButtonText + "s";
        }

        /// <summary>Left edge of the chat title, the first text right of the search box on the same line.</summary>
        private static int? TitleLeft(Bitmap image) {
            var top = WeChatVision.ReadBoth(image, new RectangleF(0.03f, 0, 0.39f, 0.15f));
            var box = WeChatSearchLogic.FindSearchBox(top);
            if (box == null) return null;
            WeChatSearchLogic.Merge(top, WeChatVision.Read(image, new RectangleF(0.22f, 0, 0.68f, 0.14f), false));
            var title = PickTitle(top, box);
            return title == null ? (int?)null : (int)Math.Round(title.X * image.Width);
        }

        internal static ScreenLine PickTitle(IEnumerable<ScreenLine> top, ScreenLine box) {
            // The plus button next to the search box is sometimes read as 「十」.
            return top.Where(l => l.X >= box.X + 3 * box.W && Math.Abs(l.CenterY - box.CenterY) <= box.H
                && l.Texts.Any(t => WeChatSearchLogic.Normalize(t).Trim('十').Length > 0)).OrderBy(l => l.X).FirstOrDefault();
        }

        internal static WeChatChatLayout From(Rectangle send, int? titleLeft, int width, int height, double dpiScale) {
            double k = dpiScale / MeasuredScale;
            double lowest = 240 * k, highest = send.X - 180 * k;
            double left = titleLeft.HasValue ? titleLeft.Value - 24 * k : 0;
            if (left < lowest || left > highest) left = Math.Max(lowest, Math.Min(Math.Min(412 * k, width * 0.26), highest));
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
