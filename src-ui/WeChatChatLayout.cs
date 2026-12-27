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
            return send == null ? null : From(send.Value, TitleLeft(image), image.Width, image.Height, dpiScale);
        }

        internal static Rectangle? FindSend(Bitmap image, double dpiScale) {
            var region = new RectangleF(0.2f, 0.7f, 0.8f, 0.3f);
            // The idle button is pale green on light grey, so it is turned into black ink first. The active one
            // is white on green, which the ordinary reading handles.
            var send = PickSend(WeChatVision.ReadInk(image, region), image.Width, image.Height, dpiScale);
            return send ?? PickSend(WeChatVision.ReadBoth(image, region), image.Width, image.Height, dpiScale);
        }

        internal static Rectangle? PickSend(IEnumerable<ScreenLine> lines, int width, int height, double dpiScale) {
            double k = dpiScale / MeasuredScale;
            var hits = lines.Where(l => l.X > 0.2 && l.Y > 0.7 && l.Bottom * height >= height - 90 * k && l.Texts.Any(IsSendLabel)).ToList();
            if (hits.Count != 1) return null;
            var h = hits[0];
            // The icon is sometimes read on its own; the button starts where the icon does.
            double left = Math.Min(h.X * width, h.Right * width - 102 * k);
            return Rectangle.FromLTRB((int)Math.Round(left), (int)Math.Round(h.Y * height), (int)Math.Round(h.Right * width), (int)Math.Round(h.Bottom * height));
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
