using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.Linq;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.3.1 cases of `--selftest-wechat`: send button anchor, safe click point, scrolling, tab strip and
    /// key chords. Like the rest it works on drawn pictures and fakes and touches no window, key or mouse.
    /// </summary>
    internal static class ControlSelfTest {
        internal static void AddCases() {
            WeChatSelfTest.Case("layout: measured windows, side panel right of the chat", MeasuredLayouts);
            WeChatSelfTest.Case("layout: click point keeps its distance at every size and scaling", SafeEverywhere);
            WeChatSelfTest.Case("layout: the button label, and text that only contains it", LabelOnly);
            WeChatSelfTest.Case("layout: none, two or misplaced buttons are refused", OnlyOneButton);
            WeChatSelfTest.Case("layout: chat title, not the plus button or a speaker", TitleIsPicked);
            WeChatSelfTest.Case("layout: the measured top row with its plus button read as O", MeasuredTopRow);
            WeChatSelfTest.Case("ocr: pale and active send button in both window sizes", OcrFindsButton);
            WeChatSelfTest.Case("ocr: a second send button in the side panel is never used", SidePanelButton);
            WeChatSelfTest.Case("layout: a border inside the claimed chat is noticed", DividerIsNoticed);
            WeChatSelfTest.Case("ocr: places in a picture taken for rotated are turned back", RotatedPlaces);
            WeChatSelfTest.Case("flow: focus is one click at the safe point and nothing else", FocusFlow);
            WeChatSelfTest.Case("flow: scrolling needs the input box and reports the end", ScrollFlow);
            WeChatSelfTest.Case("wheel: message parameters and picture comparison", WheelNumbers);
            WeChatSelfTest.Case("wheel: one real turn whenever posted ones move nothing", WheelFallback);
            WeChatSelfTest.Case("window: the browser in front is the one that is meant", FrontWindowWins);
            WeChatSelfTest.Case("tabs: page elements with a tab role never count", PageTabsAreIgnored);
            WeChatSelfTest.Case("tabs: shortcuts, wrap-around and verdicts", TabNumbers);
            WeChatSelfTest.Case("tabs: keys are released in reverse, also when focus is lost", ChordReleases);
        }

        private static void Expect(bool ok, string detail) { WeChatSelfTest.Expect(ok, detail); }

        // Measured on Weixin 4.2.1.56 at 150%: window size, send button, title left edge.
        internal static readonly Size Normal = new Size(1626, 1099), Maximised = new Size(3462, 1390);
        internal static readonly Rectangle NormalSend = new Rectangle(801, 1022, 102, 27), MaximisedSend = new Rectangle(1038, 1312, 103, 29);
        private const int TitleX = 436, ChatX = 412;

        private static void MeasuredLayouts() {
            foreach (int? title in new int?[] { ChatX, null }) {
                var n = WeChatChatLayout.From(NormalSend, title, Normal.Width, Normal.Height, 1.5);
                Expect(n != null, "normal window refused");
                if (n == null) return;
                Expect(n.ChatLeft == 412 && n.ChatRight == 951 && Math.Abs(n.InputTop - 854) <= 2, "normal " + n.ChatLeft + ".." + n.ChatRight + " top " + n.InputTop);
                Expect(n.Focus == new Point(502, 921) && n.PageNotches == 5, "normal focus " + n.Focus + " page " + n.PageNotches);
                Expect(n.Scroll == new Point(681, 483), "normal scroll " + n.Scroll);
                var m = WeChatChatLayout.From(MaximisedSend, title, Maximised.Width, Maximised.Height, 1.5);
                Expect(m != null, "maximised window refused");
                if (m == null) return;
                Expect(m.ChatLeft == 412 && Math.Abs(m.ChatRight - 1188) <= 2 && Math.Abs(m.InputTop - 1146) <= 2, "maximised " + m.ChatLeft + ".." + m.ChatRight + " top " + m.InputTop);
                Expect(m.Scroll.X < 1188 && m.Scroll.X > 412 && m.PageNotches == 7, "maximised scroll " + m.Scroll + " page " + m.PageNotches);
                // The middle of the window lies in the side panel; it must not be what gets scrolled.
                Expect(Maximised.Width / 2 > m.ChatRight, "test window has no side panel");
            }
        }

        private static void SafeEverywhere() {
            int accepted = 0;
            foreach (double scale in new[] { 1.0, 1.25, 1.5, 1.75, 2.0, 2.5 }) {
                double k = scale / 1.5;
                for (int chat = 260; chat <= 1400; chat += 60) {
                    foreach (int height in new[] { 500, 733, 1100, 1500 }) {
                        foreach (int side in new[] { 0, 450, 1500 }) {
                            foreach (int list in new[] { 275, 400 }) {
                                int h = (int)(height * scale), right = (int)((list + chat) * scale), width = right + (int)(side * scale);
                                var send = new Rectangle((int)(right - 150 * k), (int)(h - 77 * k), (int)(102 * k), (int)(27 * k));
                                foreach (int? title in new int?[] { null, (int)(list * scale), 5, width - 5 }) {
                                    var c = WeChatChatLayout.From(send, title, width, h, scale);
                                    if (c == null) continue;
                                    accepted++;
                                    string at = " scale=" + scale + " chat=" + chat + " height=" + height + " title=" + title;
                                    Expect(send.X - c.Focus.X >= 80 && send.Y - c.Focus.Y >= 60, "too close" + at);
                                    Expect(c.Focus.Y > c.InputTop && c.Focus.X > c.ChatLeft && c.ChatRight - c.ChatLeft >= 200, "outside" + at);
                                    Expect(c.ChatRight <= right + 2 && c.Scroll.X < right && c.Scroll.Y < c.InputTop, "side panel" + at);
                                    Expect(c.PageNotches >= 4 && c.PageNotches <= 9, "page" + at);
                                }
                            }
                        }
                    }
                }
            }
            Expect(accepted > 1000, "only " + accepted + " layouts accepted");
            Expect(WeChatChatLayout.From(new Rectangle(420, 1022, 102, 27), null, 430, 1099, 1.5) == null, "narrow chat accepted");
            // Gate A R1 P2-2: a list pulled wide with its border at 511 and little room for the chat.
            for (int chat = 200; chat <= 700; chat += 10) {
                var send = new Rectangle(511 + chat - 150, 1022, 102, 27);
                foreach (int border in new[] { 511, 480 }) {
                    var c = WeChatChatLayout.From(send, border, 511 + chat, 1099, 1.5);
                    if (chat >= 400) Expect(c != null, "refused a chat of " + chat);
                    if (chat <= 230) Expect(c == null, "accepted a chat of " + chat);
                    Expect(c == null || c.ChatLeft == border && c.Focus.X >= border + 48 && c.Scroll.X > border, "click left of the border, chat=" + chat);
                }
            }
            Expect(WeChatChatLayout.From(new Rectangle(801, 1022, 102, 27), 100, 1626, 1099, 1.5) == null, "impossible border replaced by a guess");
            Expect(WeChatChatLayout.From(new Rectangle(801, 250, 102, 27), null, 1626, 330, 1.5) == null, "flat chat accepted");
        }

        private static void LabelOnly() {
            foreach (string t in new[] { "发送", "O发送", "0 发 送", "○发送", "回发送", "发送(S)", "O发送（S）" }) Expect(WeChatChatLayout.IsSendLabel(t), "refused " + t);
            foreach (string t in new[] { "已发送", "不发送", "发送了", "请发送", "OO发送", "发 迭", "发送失败", "", "S", "发" }) Expect(!WeChatChatLayout.IsSendLabel(t), "accepted " + t);
        }

        private static ScreenLine LineAt(string text, Rectangle r, Size window) {
            return new ScreenLine { Text = text, X = r.X / (double)window.Width, Y = r.Y / (double)window.Height, W = r.Width / (double)window.Width, H = r.Height / (double)window.Height };
        }

        private static Rectangle? Pick(params ScreenLine[] lines) { return WeChatChatLayout.PickSend(lines, Normal.Width, Normal.Height, 1.5); }

        private static void OnlyOneButton() {
            var button = LineAt("O发送", NormalSend, Normal);
            Expect(Pick(button) == NormalSend, "button");
            Expect(Pick() == null && Pick(LineAt("已发送", NormalSend, Normal)) == null, "no button");
            // A message and a draft that consist of the same word lie higher.
            Expect(Pick(button, LineAt("发送", new Rectangle(450, 800, 60, 27), Normal), LineAt("发送", new Rectangle(440, 880, 60, 27), Normal)) == NormalSend, "message or draft");
            Expect(Stopped(() => Pick(button, LineAt("发送", new Rectangle(1450, 1022, 60, 27), Normal))) == "two_send_buttons", "two buttons");
            // Two readings of one button, one of them without its icon.
            Expect(Pick(button, LineAt("发送", new Rectangle(860, 1024, 42, 21), Normal)) == NormalSend, "same button twice");
            Expect(Pick(LineAt("发送", new Rectangle(200, 1022, 60, 27), Normal)) == null, "left column");
        }

        private static string Stopped(Action work) {
            try {
                work();
                return "";
            } catch (SwitchStopException stop) {
                return stop.Status;
            }
        }

        private static void TitleIsPicked() {
            var box = new ScreenLine { Text = "0搜索", X = 0.0921, Y = 0.0678, W = 0.0461, H = 0.0168 };
            Func<string, double, double, ScreenLine> line = (t, x, y) => new ScreenLine { Text = t, X = x, Y = y, W = 0.05, H = 0.017 };
            var title = line("示例研发群", 0.268, 0.066);
            Func<IEnumerable<ScreenLine>, ScreenLine> pick = top => WeChatChatLayout.TitleRow(top, box).FirstOrDefault(WeChatChatLayout.IsTitle);
            foreach (string plus in new[] { "O", "o", "0", "Q", "+", "＋", "×", "○", "口", "十", "⊕" }) {
                Expect(pick(new[] { box, line(plus, 0.221, 0.065), title, line("李四", 0.25, 0.12) }) == title, "plus button read as " + plus);
            }
            foreach (string name in new[] { "李", "Ab", "A组", "Tom" }) Expect(pick(new[] { box, line(name, 0.268, 0.066) }) != null, "refused title " + name);
            Expect(pick(new[] { box, line("李四", 0.25, 0.12) }) == null, "speaker");
        }

        /// <summary>What was read in the real window, where 「O」 was taken for the title and every request was refused.</summary>
        private static void MeasuredTopRow() {
            Func<string, int, int, ScreenLine> at = (text, x, w) => LineAt(text, new Rectangle(x, 71, w, 22), Normal);
            var box = at("0搜索", 131, 66);
            var all = new[] { at("0", 29, 54), box, at("O", 360, 26), at("文件传输助手", 435, 126), at("示例页签", 996, 142) };
            Func<ScreenLine[], int[], double?> left = (row, borders) => WeChatChatLayout.ChooseLeft(WeChatChatLayout.TitleRow(row, box), borders, Normal.Width, 1);
            Expect(left(all, new[] { 412 }) == 412, "border");
            Expect(Math.Abs((left(all, new int[0]) ?? 0) - 411) < 1, "title without a visible border");
            var c = WeChatChatLayout.From(new Rectangle(802, 1028, 102, 27), left(all, new[] { 412 }), Normal.Width, Normal.Height, 1.5);
            Expect(c != null && c.ChatLeft == 412 && c.ChatRight == 952 && c.Focus == new Point(502, 927) && c.Scroll == new Point(682, 486), "layout");
            // The only button is the one of the side panel.
            Expect(left(all, new[] { 412, 951 }) == null && left(all, new[] { 951 }) == null, "side panel");
            Expect(left(new[] { box, at("O", 360, 26), at("A", 436, 14), at("示例页签", 996, 142) }, new[] { 951 }) == null, "side panel, short title");
            // Title or plus button not read; chat list pulled wider; border drawn as two lines.
            Expect(left(new[] { box }, new[] { 412 }) == 412 && left(new[] { box, at("O", 548, 26), at("李", 624, 21) }, new[] { 600 }) == 600, "other rows");
            Expect(left(all, new[] { 372, 412 }) == 412, "narrow strip beside the border");
        }

        /// <summary>The lower part of a chat with a message list, an input box, a toolbar and a side panel.</summary>
        internal static Bitmap DrawChat(Size window, Rectangle send, bool active, bool button, string draft, int sideButton = 0, bool sideActive = false,
            string title = "示例研发群(12)") {
            var image = new Bitmap(window.Width, window.Height);
            using (var g = Graphics.FromImage(image))
            using (var pane = new SolidBrush(Color.FromArgb(245, 245, 245)))
            using (var white = new SolidBrush(Color.White))
            using (var ink = new SolidBrush(Color.FromArgb(25, 25, 25)))
            using (var bubble = new SolidBrush(Color.FromArgb(149, 236, 105)))
            using (var font = new Font("Microsoft YaHei UI", 21, GraphicsUnit.Pixel)) {
                g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
                g.SmoothingMode = SmoothingMode.AntiAlias;
                int right = send.Right + 48, inputTop = send.Y - 167;
                g.Clear(Color.FromArgb(237, 237, 237));
                g.FillRectangle(pane, 412, 0, right - 412, window.Height);
                g.DrawString("搜索", font, Brushes.Gray, 130, 63);
                g.DrawString(title, font, ink, TitleX - 4, 60);
                using (var ring = new Pen(Color.FromArgb(90, 90, 90), 2.5f)) g.DrawEllipse(ring, 361, 63, 24, 24);
                for (int i = 0; i < 8; i++) g.DrawString("示例联系人" + i, font, ink, 160, 130 + i * 110);
                g.FillRectangle(white, 480, inputTop - 60, 150, 44);
                g.DrawString("发送", font, ink, 490, inputTop - 52);
                g.FillRectangle(bubble, right - 260, inputTop - 130, 190, 44);
                g.DrawString("好的，已发送", font, ink, right - 255, inputTop - 122);
                g.DrawLine(Pens.LightGray, 412, inputTop, right, inputTop);
                g.DrawString(draft, font, ink, 440, inputTop + 50);
                if (button) DrawButton(g, font, send, active);
                if (right < window.Width) {
                    g.FillRectangle(white, right, 0, window.Width - right, window.Height);
                    for (int i = 0; i < 9; i++) g.DrawString("群公告示例文字 " + i, font, ink, right + 40, 90 + i * 110);
                }
                if (sideButton > 0) DrawButton(g, font, new Rectangle(sideButton, send.Y, send.Width, send.Height), sideActive);
            }
            return image;
        }

        /// <summary>
        /// `at` is where the pale label with its icon is read. The active button is another shape: a pill of
        /// 48 by 27 DIP without the icon, with the same right edge and a little higher.
        /// </summary>
        internal static Rectangle PillOf(Rectangle at) { return new Rectangle(at.Right - 72, at.Y - 12, 72, 40); }

        /// <summary>Colours measured on Weixin 4.2.1.56: edge #00B96F, thin label, #50CF9C in the middle.</summary>
        internal static void DrawPill(Graphics g, Rectangle at) {
            using (var fill = new SolidBrush(Color.FromArgb(0, 185, 111)))
            using (var middle = new SolidBrush(Color.FromArgb(80, 207, 156)))
            using (var stroke = new Pen(Color.FromArgb(235, 255, 255, 255), 1.1f)) {
                // Rounded corners, cut in whole pixels so the size is exact.
                g.SmoothingMode = SmoothingMode.None;
                g.FillRectangle(fill, at.X + 4, at.Y, at.Width - 8, at.Height);
                g.FillRectangle(fill, at.X + 1, at.Y + 1, at.Width - 2, at.Height - 2);
                g.FillRectangle(fill, at.X, at.Y + 4, at.Width, at.Height - 8);
                g.SmoothingMode = SmoothingMode.AntiAlias;
                // Two characters of which only a few hairlines are left, so no reading makes 「发送」 of them.
                foreach (int x in new[] { at.X + 15, at.X + 39 }) {
                    g.DrawLine(stroke, x, at.Y + 14, x + 18, at.Y + 14);
                    g.DrawLine(stroke, x + 9, at.Y + 9, x + 2, at.Y + 30);
                    g.DrawLine(stroke, x + 5, at.Y + 20, x + 17, at.Y + 30);
                }
                g.SmoothingMode = SmoothingMode.None;
                g.FillRectangle(middle, at.X + at.Width / 2 - 1, at.Y + at.Height / 2 - 1, 3, 3);
                g.SmoothingMode = SmoothingMode.AntiAlias;
            }
        }

        private static void DrawButton(Graphics g, Font font, Rectangle at, bool active) {
            if (active) {
                DrawPill(g, PillOf(at));
                return;
            }
            using (var fill = new SolidBrush(Color.FromArgb(240, 240, 240)))
            using (var label = new SolidBrush(Color.FromArgb(206, 232, 216)))
            using (var icon = new Pen(label.Color, 2.5f)) {
                g.FillRectangle(fill, at.X - 16, at.Y - 10, at.Width + 32, at.Height + 20);
                g.DrawEllipse(icon, at.X + 2, at.Y + 3, 20, 20);
                g.DrawString("发送", font, label, at.X + 56, at.Y - 1);
            }
        }

        private static void SidePanelButton() {
            int stopped = 0, refused = 0;
            foreach (var window in new[] { new { Size = Normal, Send = NormalSend }, new { Size = Maximised, Send = MaximisedSend } }) {
                int chatRight = window.Send.Right + 48;
                foreach (int side in new[] { chatRight + 18, window.Size.Width - 150 }) {
                    foreach (bool sideActive in new[] { false, true }) {
                        foreach (int main in new[] { 0, 1, 2 }) {
                            // main: no input box in the chat, idle button, active button.
                            using (var image = DrawChat(window.Size, window.Send, main == 2, main > 0, "", side, sideActive)) {
                                string tag = window.Size.Width + " main=" + main + " side=" + side + (sideActive ? " active" : " idle");
                                WeChatChatLayout layout = null;
                                if (Stopped(() => layout = WeChatChatLayout.Find(image, 1.5)) == "two_send_buttons") stopped++;
                                else if (layout == null) refused++;
                                // Only the button of the chat itself may ever be used.
                                Expect(layout == null || main > 0 && Math.Abs(layout.Send.Right - window.Send.Right) <= 12,
                                    "used " + (layout == null ? "" : layout.Send + " chat " + layout.ChatLeft + ".." + layout.ChatRight) + " " + tag);
                                Expect(layout == null || layout.Scroll.X < chatRight, "scrolls the side panel " + tag);
                            }
                        }
                    }
                }
            }
            WeChatSelfTest.Note("side panel: two buttons seen " + stopped + ", refused otherwise " + refused + " of 24");
            Expect(stopped >= 14, "only " + stopped + " of 16 pairs were seen as two buttons");
        }

        private static void DividerIsNoticed() {
            var upper = new Rectangle(50, 20, 500, 300);
            var lower = new Rectangle(50, 340, 500, 100);
            var edges = new List<int>();
            Func<Action<Graphics>, bool> edge = draw => {
                using (var image = new Bitmap(600, 460)) {
                    using (var g = Graphics.FromImage(image)) {
                        g.Clear(Color.FromArgb(245, 245, 245));
                        draw(g);
                    }
                    edges = WeChatVision.VerticalEdges(image, upper, lower);
                    return edges.Count > 0;
                }
            };
            using (var line = new Pen(Color.FromArgb(240, 240, 240))) {
                Expect(!edge(g => { }), "plain");
                Expect(edge(g => g.DrawLine(line, 300, 0, 300, 460)), "thin pale line");
                Expect(edge(g => g.FillRectangle(Brushes.White, 300, 0, 300, 460)) && edges[0] == 300, "other background " + edges.FirstOrDefault());
                Expect(!edge(g => g.DrawLine(line, 0, 330, 600, 330)), "line above the input box");
                Expect(!edge(g => g.FillRectangle(Brushes.White, 100, 0, 200, 325)), "tall picture in the messages");
                Expect(!edge(g => g.FillRectangle(Brushes.White, 40, 335, 300, 125)), "framed input box");
            }
        }

        private static void WheelFallback() {
            // After how many posted turns the picture stops changing; 0 is a window that ignores them.
            Func<int, bool, int, bool, string> run = (bursts, untilStill, works, realWorks) => {
                int posts = 0, real = 0;
                bool changed = false;
                bool result = WheelScroll.Turns(bursts, untilStill, () => { },
                    () => { if (++posts <= works) changed = true; },
                    () => { bool was = changed; changed = false; return was; },
                    () => { real++; changed = realWorks; return true; });
                return result + " " + posts + " " + real;
            };
            foreach (bool untilStill in new[] { false, true }) {
                Expect(run(1, untilStill, 0, true) == "True 1 1" && run(1, untilStill, 0, false) == "False 1 1", "page " + untilStill);
                Expect(run(1, untilStill, 1, true) == "True 1 0", "page moved " + untilStill);
            }
            Expect(run(6, true, 0, true) == "True 1 1", "browser edge ignored: " + run(6, true, 0, true));
            Expect(run(6, true, 0, false) == "False 1 1", "browser edge reached");
            Expect(run(6, true, 2, true) == "True 3 0" && run(6, true, 9, true) == "True 6 0", "browser edge " + run(6, true, 2, true));
            Expect(run(3, false, 0, true) == "True 3 1" && run(3, false, 3, true) == "True 3 0", "chat edge");
        }

        private static void FrontWindowWins() {
            var none = int.MaxValue;
            Func<int, int, int, int> choose = (front, rankA, rankB) => (int)AppWindowBridge.Choose(new[] { "first", "second" }, (IntPtr)front,
                name => name == "first"
                    ? new List<KeyValuePair<IntPtr, int>> { new KeyValuePair<IntPtr, int>((IntPtr)10, none), new KeyValuePair<IntPtr, int>((IntPtr)11, rankA), new KeyValuePair<IntPtr, int>((IntPtr)12, rankA) }
                    : new List<KeyValuePair<IntPtr, int>> { new KeyValuePair<IntPtr, int>((IntPtr)21, rankB), new KeyValuePair<IntPtr, int>((IntPtr)22, 0) });
            Expect(choose(21, 0, 0) == 21 && choose(22, 0, 0) == 22, "second browser in front");
            Expect(choose(12, 0, 0) == 12 && choose(11, 0, 0) == 11, "lower window of the first browser");
            Expect(choose(99, 0, 0) == 11 && choose(0, 0, 0) == 11, "another app in front keeps the order");
            Expect(choose(10, 0, 0) == 11 && choose(21, 0, none) == 11 && choose(21, 0, 40) == 11, "helper or login window in front");
            Expect(choose(99, none, 0) == 21 && choose(99, 4, 0) == 11, "priority without a front window");
        }

        private static void OcrFindsButton() {
            foreach (var window in new[] { new { Size = Normal, Send = NormalSend }, new { Size = Maximised, Send = MaximisedSend },
                // No side panel: little other text, so the pale button is harder to read.
                new { Size = new Size(1477, 1134), Send = new Rectangle(1327, 1057, 102, 27) }, new { Size = new Size(1864, 1136), Send = new Rectangle(1714, 1059, 102, 27) } }) {
                foreach (bool active in new[] { false, true }) {
                    string tag = " " + window.Size.Width + (active ? " active" : " idle");
                    using (var image = DrawChat(window.Size, window.Send, active, true, active ? "发送" : "")) {
                        var clock = System.Diagnostics.Stopwatch.StartNew();
                        var layout = WeChatChatLayout.Find(image, 1.5);
                        WeChatSelfTest.Note("anchor" + tag + ": " + clock.ElapsedMilliseconds + "ms");
                        Expect(layout != null, "not found" + tag);
                        if (layout == null) continue;
                        var place = active ? PillOf(window.Send) : window.Send;
                        Expect(Math.Abs(layout.Send.Right - place.Right) <= 12 && Math.Abs(layout.Send.X - place.X) <= 12 && Math.Abs(layout.Send.Y - place.Y) <= 8, "place " + layout.Send + tag);
                        Expect(Math.Abs(layout.ChatLeft - 412) <= 12, "left " + layout.ChatLeft + tag);
                        Expect(window.Send.X - layout.Focus.X >= 80 && window.Send.Y - layout.Focus.Y >= 60, "distance " + layout.Focus + tag);
                        Expect(layout.ChatLeft == 412 && WeChatVision.Read(image, new RectangleF(0.2f, 0, 0.1f, 0.14f), false).Concat(WeChatVision.ReadBoth(image, new RectangleF(0.03f, 0, 0.39f, 0.15f)))
                            .Any(l => Math.Abs(l.X * image.Width - 360) < 8), "plus button not read, so the case proves nothing" + tag);
                        Expect(layout.ChatRight < window.Send.Right + 64, "side panel " + layout.ChatRight + tag);
                    }
                }
                using (var image = DrawChat(window.Size, window.Send, false, false, "发送")) {
                    Expect(WeChatChatLayout.Find(image, 1.5) == null, "button invented " + window.Size.Width);
                }
            }
        }

        /// <summary>The angle is clockwise around the middle of the picture, as the overlay sample of Windows applies it.</summary>
        private static void RotatedPlaces() {
            var line = new ScreenLine { X = 1090, Y = 395, W = 20, H = 10 };
            WeChatVision.TurnBack(line, 90, 600, 400);
            Expect(Math.Abs(line.CenterX - 600) < 0.01 && Math.Abs(line.CenterY - 900) < 0.01 && line.W == 20, "quarter turn " + line.X + "," + line.Y);
            // Measured: 「发送」 on the 3462 wide window came back 26 pixels too low.
            line = new ScreenLine { X = 990, Y = 395, W = 20, H = 10 };
            WeChatVision.TurnBack(line, -3.7, 600, 400);
            Expect(Math.Abs(line.CenterY - 374.2) < 0.1 && Math.Abs(line.CenterX - 999.2) < 0.1, "small angle " + line.CenterX + "," + line.CenterY);
        }

        private sealed class FakeChat : IWeChatChat {
            internal WeChatChatLayout Layout = WeChatChatLayout.From(NormalSend, ChatX, Normal.Width, Normal.Height, 1.5);
            internal Rectangle? Second = NormalSend;
            internal bool Moves = true;
            internal string Log = "", Status = "", Detail = "";

            public WeChatChatLayout FindLayout() { return Layout; }
            public Rectangle? FindSend() { return Second; }
            public void Click(Point at) { Log += "click:" + at.X + "," + at.Y; }
            public bool ScrollHistory(WeChatChatLayout layout, string direction) {
                Log += "scroll:" + direction;
                return Moves;
            }

            internal string Do(string action) {
                Log = "";
                try {
                    WeChatChatActions.RunCore(this, action, (s, d) => { Status = s; Detail = d; });
                } catch (SwitchStopException stop) {
                    Status = stop.Status;
                    Detail = stop.Message;
                }
                return Status;
            }
        }

        private static void FocusFlow() {
            var f = new FakeChat();
            Expect(f.Do("focus") == "ok" && f.Log == "click:502,921" && f.Detail == "光标已聚焦微信输入框", f.Status + f.Log + f.Detail);
            f = new FakeChat { Layout = null };
            Expect(f.Do("focus") == "no_input_box" && f.Log == "" && f.Detail == "当前微信未打开聊天输入框", f.Status + f.Log + f.Detail);
            f = new FakeChat { Second = null };
            Expect(f.Do("focus") == "layout_changed" && f.Log == "", f.Status + f.Log);
            f = new FakeChat { Second = MaximisedSend };
            Expect(f.Do("focus") == "layout_changed" && f.Log == "", f.Status + f.Log);
            Expect(f.Do("send") == "failed" && f.Log == "" && f.Do("") == "failed", f.Status + f.Log);
        }

        private static void ScrollFlow() {
            var f = new FakeChat();
            Expect(f.Do("down") == "ok" && f.Log == "scroll:down" && f.Detail == "已向下翻页", f.Status + f.Log + f.Detail);
            Expect(f.Do("bottom") == "ok" && f.Detail == "已滚向底部" && f.Do("top") == "ok" && f.Detail == "已滚向顶部", f.Detail);
            f.Moves = false;
            Expect(f.Do("up") == "at_boundary" && f.Detail == "已到顶部" && f.Do("bottom") == "at_boundary" && f.Detail == "已到底部", f.Status + f.Detail);
            f.Layout = null;
            Expect(f.Do("down") == "no_input_box" && f.Log == "", f.Status + f.Log);
        }

        private static void WheelNumbers() {
            foreach (int n in new[] { 5, -5, 12, -12, 250, -250 }) {
                Expect((short)((WheelScroll.WheelParam(n).ToInt64() >> 16) & 0xFFFF) == n * 120 && (WheelScroll.WheelParam(n).ToInt64() & 0xFFFF) == 0, "delta " + n);
            }
            foreach (var p in new[] { new Point(681, 483), new Point(-1200, 300), new Point(3000, -200) }) {
                long l = WheelScroll.PointParam(p.X, p.Y).ToInt64();
                Expect((short)(l & 0xFFFF) == p.X && (short)((l >> 16) & 0xFFFF) == p.Y, "point " + p);
            }
            using (var a = new Bitmap(300, 300))
            using (var b = new Bitmap(300, 300)) {
                using (var g = Graphics.FromImage(b)) g.FillRectangle(Brushes.Red, 100, 100, 100, 30);
                var all = new Rectangle(0, 0, 300, 300);
                Expect(WheelScroll.ChangedShare(a, a, all) == 0 && WheelScroll.ChangedShare(a, b, all) > 0.02, "comparison");
                Expect(WheelScroll.ChangedShare(a, b, new Rectangle(0, 200, 300, 100)) == 0, "outside the watched part");
            }
            Expect(BrowserTabBridge.PageNotches(1390, 1.5) == 7 && BrowserTabBridge.PageNotches(300, 1.5) == 3 && BrowserTabBridge.PageNotches(4000, 1.0) == 12, "page");
        }

        private sealed class Node {
            internal string Name;
            internal BrowserTabBridge.NodeKind Kind = BrowserTabBridge.NodeKind.Other;
            internal double? Top = 0;
            internal Node[] Children = new Node[0];
        }

        private static Node TabNode(string name, double top) { return new Node { Name = name, Top = top, Kind = BrowserTabBridge.NodeKind.Tab }; }

        private static void PageTabsAreIgnored() {
            var strip = new Node { Name = "strip", Children = new[] { TabNode("a", -8), TabNode("b", 6), TabNode("c", 119) } };
            // A page scrolled to its top on a small display starts above the 120px line.
            var page = new Node { Name = "page", Top = 95, Kind = BrowserTabBridge.NodeKind.Page, Children = new[] { TabNode("aria-in-page", 100) } };
            var low = new Node { Name = "side", Top = 120, Children = new[] { TabNode("aria-low", 60) } };
            var root = new Node { Children = new[] { new Node { Top = null, Children = new[] { strip, page } }, low, TabNode("aria-edge", 120), TabNode("aria-far", 700) } };
            var found = BrowserTabBridge.Collect(root, n => n.Children, n => n.Kind, n => n.Top, 0).Select(n => n.Name);
            Expect(string.Join(",", found) == "a,b,c", string.Join(",", found));
            found = BrowserTabBridge.Collect(root, n => n.Children, n => n.Kind, n => n.Top, -8).Select(n => n.Name);
            Expect(string.Join(",", found) == "a,b", "window above the screen edge: " + string.Join(",", found));
        }

        private static void TabNumbers() {
            Func<string, string> keys = a => string.Join("+", (BrowserTabBridge.KeysFor(a) ?? new ushort[0]).Select(k => k.ToString("X")));
            Expect(keys("next") == "A2+9" && keys("prev") == "A2+A0+9" && keys("1") == "A2+31" && keys("8") == "A2+38" && keys("last") == "A2+39", "keys");
            foreach (string bad in new[] { "9", "0", "10", "", "focus", "W" }) Expect(BrowserTabBridge.KeysFor(bad) == null, "accepted " + bad);
            Func<string, int, int, int, TabVerdict> judge = BrowserTabBridge.Judge;
            Expect(judge("next", 2, 0, 3) == TabVerdict.Done && judge("prev", 0, 2, 3) == TabVerdict.Done, "wrap-around");
            Expect(judge("next", 1, 1, 3) == TabVerdict.Elsewhere && judge("3", 0, 0, 5) == TabVerdict.Elsewhere, "nothing happened");
            Expect(judge("3", 0, 2, 5) == TabVerdict.Done && judge("last", 0, 4, 5) == TabVerdict.Done, "number");
            Expect(judge("8", 0, 0, 5) == TabVerdict.OnlySoMany && judge("next", 0, 0, 1) == TabVerdict.OnlySoMany, "too few");
            Expect(judge("2", 0, -1, 0) == TabVerdict.Unknown && judge("next", -1, 1, 3) == TabVerdict.Unknown, "unreadable strip");
        }

        private static void ChordReleases() {
            var keys = BrowserTabBridge.KeysFor("prev");
            for (int allowed = 0; allowed <= 3; allowed++) {
                var log = new List<string>();
                int asked = 0;
                bool stopped = false;
                try {
                    NativeInput.Chord(keys, () => { if (asked++ >= allowed) throw new SwitchStopException("focus_lost", ""); },
                        (k, up) => log.Add((up ? "-" : "+") + k.ToString("X")));
                } catch (SwitchStopException) {
                    stopped = true;
                }
                string want = new[] { "", "+A2,-A2", "+A2,+A0,-A0,-A2", "+A2,+A0,+9,-9,-A0,-A2" }[allowed];
                Expect(string.Join(",", log) == want && stopped == allowed < 3, allowed + ": " + string.Join(",", log));
            }
        }
    }
}
