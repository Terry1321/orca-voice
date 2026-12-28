using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Web.Script.Serialization;

namespace OrcaVoiceV5 {
    /// <summary>
    /// `OrcaVoice.exe --selftest-v70 [report.txt]`: chat list geometry, screen numbers, the message card and
    /// opening pages, on drawn pictures and fakes. Shows no window, presses no key, moves no mouse and does
    /// not touch the clipboard. It also searches this very program for the confirm key.
    /// </summary>
    internal static class DesktopSelfTest {
        [DllImport("user32.dll")] private static extern int GetWindowLong(IntPtr hWnd, int index);

        internal static int Run(string reportPath) {
            WeChatSelfTest.Case("list: rows start at 80 DIP and are 65 DIP high at every scaling", RowsAtRest);
            WeChatSelfTest.Case("list: a maximised window's invisible border is taken out", MaximisedBorder);
            WeChatSelfTest.Case("list: rows follow the avatars after any scroll distance", PhaseFollowsAvatars);
            WeChatSelfTest.Case("list: after three rows the former fourth chat is number 1", FormerFourthIsFirst);
            WeChatSelfTest.Case("list: another width, few chats, dark colours, badges and a selected row", UnusualLists);
            WeChatSelfTest.Case("list: contact pages and empty windows get no numbers", NoList);
            WeChatSelfTest.Case("numbers: the layer takes no focus and no click", LayerStyles);
            WeChatSelfTest.Case("numbers: badges lie on their rows and nowhere else", BadgesOnRows);
            WeChatSelfTest.Case("elements: dangerous buttons, duplicates, page before frame, 30 at most", ElementsPicked);
            WeChatSelfTest.Case("draft: bright green #07C160 counts, the pale button does not", BrightButton);
            WeChatSelfTest.Case("draft: the measured 72x40 pill #00B96F is the button, though nothing can read it", PillIsButton);
            WeChatSelfTest.Case("draft: the pill keeps every place of the empty chat, at every scaling", PillKeepsPlaces);
            WeChatSelfTest.Case("draft: green bubbles, pictures and flat blocks are no button, two buttons stop", PillLookalikes);
            WeChatSelfTest.Case("draft: fill, send, focus and scroll on pictures of the measured window", PillFlow);
            WeChatSelfTest.Case("draft: a similar or changed title is another chat", TitlesDiffer);
            WeChatSelfTest.Case("draft: title and button read from a drawn chat", ReadsDrawnChat);
            WeChatSelfTest.Case("draft: fill never clicks send; send clicks once, after everything matched", DraftFlow);
            WeChatSelfTest.Case("draft: every doubt before the click is not_sent, every doubt after it unknown", DraftDoubts);
            WeChatSelfTest.Case("pages: new tab, checked address, confirm once, clipboard back", PageFlow);
            WeChatSelfTest.Case("pages: only http and https in one line", WebAddresses);
            WeChatSelfTest.Case("privacy: without the core nothing is logged but command names, and saving says it failed", NothingLeaks);
            WeChatSelfTest.Case("plan: messages from the core are read completely", PlanIsParsed);
            WeChatSelfTest.Case("audit: the confirm key exists in BrowserNavBridge only", NoConfirmKey);
            NumbersSelfTest.AddCases();
            return WeChatSelfTest.Finish(reportPath);
        }

        /// <summary>`--capture-v70-shots dir`: the new cards with made-up content, one picture each.</summary>
        internal static int CaptureCards(string dir) {
            System.IO.Directory.CreateDirectory(dir);
            var bubble = new BubbleWindow(null, null);
            Action<string, StateDto> shoot = (name, st) => {
                bubble.ApplyState(st);
                SavePicture(bubble, System.IO.Path.Combine(dir, name + ".png"));
            };
            shoot("1_wechat_draft", new StateDto { State = "preview_wechat_draft", Epoch = 1, WechatRecipient = "示例研发群(12)", PendingPrompt = "收到，我下午三点前把文档发出来。" });
            shoot("2_wechat_bar", new StateDto { State = "reading_wechat", Epoch = 2 });
            shoot("3_browser_choices", new StateDto { State = "reading_browser", Epoch = 3, Choices = { "示例周报", "示例周报模板", "周报归档" }, StatusHint = "收藏夹里有 3 条「周报」· 说「第一个 / 第二个…」" });
            shoot("4_screen_bar", new StateDto { State = "reading_screen", Epoch = 4 });
            shoot("7_continue", new StateDto { State = "listening", Epoch = 5, DictationFor = "wechat", WechatRecipient = "示例研发群(12)", TextBefore = "收到，我下午三点前把文档发出来。", StatusHint = "请接着说，新内容会加在原文后面（原文已保留）" });
            shoot("8_bot_draft", new StateDto { State = "preview_confirm", Epoch = 6, SelectedBot = new BotDto { Name = "主助理", LocationLabel = "本机" }, PendingPrompt = "请整理今天的任务。" });
            shoot("9_browser_bar", new StateDto { State = "reading_browser", Epoch = 7 });
            bubble.Close();
            foreach (bool cloud in new[] { false, true }) {
                var settings = new SettingsWindow(null) { AllowRealClose = true };
                settings.ApplySettingsSnapshot(new SettingsSnapshotDto { AsrMode = cloud ? "cloud_first" : "auto", AsrCloudBaseUrl = "https://example.com/v1", AsrCloudModel = "example-asr" });
                settings.SelectTab("cloud");
                SavePicture(settings, System.IO.Path.Combine(dir, cloud ? "6_asr_cloud.png" : "5_asr_local.png"));
            }
            return 0;
        }

        /// <summary>Lays the content out on its own, so it does not matter whether the window is on the screen.</summary>
        private static void SavePicture(System.Windows.Window window, string path) {
            var card = (System.Windows.FrameworkElement)window.Content;
            window.Content = null;
            card.Measure(new System.Windows.Size(window.Width, 1600));
            card.Arrange(new System.Windows.Rect(0, 0, window.Width, card.DesiredSize.Height));
            card.UpdateLayout();
            int w = (int)Math.Ceiling(card.ActualWidth), h = (int)Math.Ceiling(card.ActualHeight);
            var visual = new System.Windows.Media.DrawingVisual();
            using (var dc = visual.RenderOpen()) {
                dc.DrawRectangle(System.Windows.Media.Brushes.Gainsboro, null, new System.Windows.Rect(0, 0, w, h));
                var whole = new System.Windows.Media.VisualBrush(card) {
                    ViewboxUnits = System.Windows.Media.BrushMappingMode.Absolute, Viewbox = new System.Windows.Rect(0, 0, w, h)
                };
                dc.DrawRectangle(whole, null, new System.Windows.Rect(0, 0, w, h));
            }
            var target = new System.Windows.Media.Imaging.RenderTargetBitmap(w * 3 / 2, h * 3 / 2, 144, 144, System.Windows.Media.PixelFormats.Pbgra32);
            target.Render(visual);
            var png = new System.Windows.Media.Imaging.PngBitmapEncoder();
            png.Frames.Add(System.Windows.Media.Imaging.BitmapFrame.Create(target));
            using (var file = System.IO.File.Create(path)) png.Save(file);
            window.Content = card;
        }

        private static void Expect(bool ok, string detail) { WeChatSelfTest.Expect(ok, detail); }

        private sealed class ListPicture {
            internal double Scale = 1.5, ScrolledDip, RightDip = 272.7, RowDip = 65;
            internal int Border, HeightDip = 733, Chats = 40, Selected = -1;
            internal bool Dark, Badges;

            internal Rectangle Client { get { return new Rectangle(Border, Border, (int)(948 * Scale), (int)(HeightDip * Scale)); } }

            /// <summary>Colour of the avatar tells which chat it is.</summary>
            internal static Color AvatarOf(int chat) { return Color.FromArgb(40 + chat * 5, 90 + chat % 3 * 40, 200 - chat * 4); }

            internal Bitmap Draw() {
                var c = Client;
                var image = new Bitmap(c.Width + 2 * Border, c.Height + 2 * Border);
                Color rail = Dark ? Color.FromArgb(46, 46, 46) : Color.FromArgb(230, 230, 230), side = Dark ? Color.FromArgb(32, 32, 32) : Color.FromArgb(247, 247, 247);
                Color pane = Dark ? Color.FromArgb(22, 22, 22) : Color.FromArgb(237, 237, 237), chosen = Dark ? Color.FromArgb(60, 60, 60) : Color.FromArgb(222, 222, 222);
                Func<double, float> px = v => (float)(v * Scale + Border);
                using (var g = Graphics.FromImage(image))
                using (var ink = new SolidBrush(Dark ? Color.FromArgb(215, 215, 215) : Color.FromArgb(25, 25, 25)))
                using (var font = new Font("Microsoft YaHei UI", (float)(14 * Scale), GraphicsUnit.Pixel)) {
                    g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
                    g.Clear(Color.Black);
                    Fill(g, rail, px(0), px(0), 66 * Scale, HeightDip * Scale);
                    Fill(g, side, px(66), px(0), (RightDip - 66) * Scale, HeightDip * Scale);
                    Fill(g, pane, px(RightDip), px(0), (948 - RightDip) * Scale, HeightDip * Scale);
                    g.SetClip(new RectangleF(px(66), px(80), (float)((RightDip - 66) * Scale), (float)((HeightDip - 80) * Scale)));
                    for (int i = 0; i < Chats; i++) {
                        double y = 80 + i * RowDip - ScrolledDip;
                        if (y > HeightDip || y + RowDip < 80) continue;
                        if (i == Selected) Fill(g, chosen, px(66), px(y), (RightDip - 66) * Scale, RowDip * Scale);
                        Fill(g, AvatarOf(i), px(78), px(y + (RowDip - 40) / 2), 40 * Scale, 40 * Scale);
                        if (Badges && i % 2 == 0) Fill(g, Color.FromArgb(250, 81, 81), px(110), px(y + (RowDip - 40) / 2 - 5), 16 * Scale, 14 * Scale);
                        g.DrawString("示例联系人" + i, font, ink, px(128), px(y + 11));
                        g.DrawString("示例消息", font, Brushes.Gray, px(128), px(y + 33));
                    }
                }
                return image;
            }

            private static void Fill(Graphics g, Color color, float x, float y, double w, double h) {
                using (var b = new SolidBrush(color)) g.FillRectangle(b, x, y, (float)w, (float)h);
            }

            internal WeChatListLayout Read() { using (var image = Draw()) return WeChatListLayout.Find(image, Scale, Client); }

            /// <summary>Empty when every row is the right chat at the right place, otherwise what is wrong.</summary>
            internal string Check(string tag) {
                using (var image = Draw()) {
                    var list = WeChatListLayout.Find(image, Scale, Client);
                    if (list == null) return "no list" + tag;
                    // The first chat whose upper edge is not cut by more than two pixels.
                    int first = (int)Math.Ceiling((ScrolledDip * Scale - 2.01) / (RowDip * Scale));
                    int complete = Math.Min(Math.Min(WeChatListLayout.MaxRows, Chats - first), (int)Math.Floor(((HeightDip - 80 + ScrolledDip - first * RowDip) * Scale + 2) / (RowDip * Scale)));
                    if (Math.Abs(list.Rows.Count - complete) > (complete == WeChatListLayout.MaxRows ? 0 : 1)) return "rows " + list.Rows.Count + " instead of " + complete + tag;
                    for (int i = 0; i < list.Rows.Count; i++) {
                        double top = (80 + (first + i) * RowDip - ScrolledDip) * Scale + Border;
                        var r = list.Rows[i];
                        if (Math.Abs(r.Y - top) > 3 && !(i == 0 && top < r.Y && r.Y - top < 4)) return "row " + (i + 1) + " at " + r.Y + " instead of " + top + tag;
                        var seen = image.GetPixel((int)(90 * Scale) + Border, r.Y + r.Height / 2);
                        if (seen.ToArgb() != AvatarOf(first + i).ToArgb()) return "row " + (i + 1) + " is another chat" + tag;
                    }
                    if (Math.Abs(list.Left - (66 * Scale + Border)) > 3 || Math.Abs(list.Right - (RightDip * Scale + Border)) > 3) return "borders " + list.Left + ".." + list.Right + tag;
                    return "";
                }
            }
        }

        private static readonly double[] Scales = { 1.0, 1.25, 1.5, 1.75, 2.0 };

        private static void Check(ListPicture p, string tag) {
            string problem = p.Check(tag);
            Expect(problem.Length == 0, problem);
        }

        private static void RowsAtRest() {
            foreach (double k in Scales) Check(new ListPicture { Scale = k }, " scale=" + k);
            var list = new ListPicture().Read();
            Expect(list != null && list.Rows[0].Y == 120 && list.Rows[1].Y == 218 && list.Left == 99 && Math.Abs(list.Right - 409) <= 1, "150%: " + (list == null ? "none" : list.Left + ".." + list.Right + " " + list.Rows[0]));
        }

        private static void MaximisedBorder() {
            foreach (int border in new[] { 8, 11, 12 }) Check(new ListPicture { Border = border, HeightDip = 900 }, " border=" + border);
        }

        private static void PhaseFollowsAvatars() {
            foreach (double k in Scales) {
                for (double dip = 3; dip < 200; dip += 6.5) {
                    // A row cut by 2 to 4 pixels may count either way: the avatars are read to a pixel.
                    double cut = dip % 65 * k;
                    if (cut <= 2 || cut > 4) Check(new ListPicture { Scale = k, ScrolledDip = dip }, " scale=" + k + " scrolled=" + dip);
                }
            }
        }

        private static void FormerFourthIsFirst() {
            foreach (double dip in new[] { 195.0, 194.0, 195.0 - 32.5 }) {
                var p = new ListPicture { ScrolledDip = dip };
                using (var image = p.Draw()) {
                    var list = WeChatListLayout.Find(image, p.Scale, p.Client);
                    var first = list == null ? Rectangle.Empty : list.Rows[0];
                    Expect(list != null && image.GetPixel(135, first.Y + first.Height / 2).ToArgb() == ListPicture.AvatarOf(3).ToArgb(), "scrolled " + dip);
                }
            }
        }

        private static void UnusualLists() {
            Check(new ListPicture { RightDip = 340 }, " wide");
            Check(new ListPicture { Chats = 3 }, " three chats");
            foreach (bool dark in new[] { false, true }) {
                Check(new ListPicture { Dark = dark, Badges = true, Selected = 2, ScrolledDip = 20 }, " dark=" + dark);
                Check(new ListPicture { Dark = dark, Badges = true, Selected = 0 }, " first selected, dark=" + dark);
            }
        }

        private static void NoList() {
            Expect(new ListPicture { Chats = 0 }.Read() == null, "empty window");
            foreach (double row in new[] { 42.0, 52.0, 90.0 }) Expect(new ListPicture { RowDip = row, Chats = 30 }.Read() == null, "rows of " + row);
        }

        private static NumberLayer LayerOf(ListPicture p, Point at) {
            var list = p.Read();
            var c = p.Client;
            return new NumberLayer {
                Scale = p.Scale, IsWeChatList = true, Rect = new AppWindowBridge.RECT { Left = at.X, Top = at.Y, Right = at.X + c.Right + p.Border, Bottom = at.Y + c.Bottom + p.Border },
                Marks = list.Rows.Select((r, i) => new NumberMark { Number = i + 1, Place = new Rectangle(at.X + r.X, at.Y + r.Y, r.Width, r.Height) }).ToList()
            };
        }

        private static void LayerStyles() {
            var make = typeof(VisualNumberOverlay).GetConstructor(BindingFlags.NonPublic | BindingFlags.Instance, null, Type.EmptyTypes, null);
            using (var form = (VisualNumberOverlay)make.Invoke(null)) {
                // Creates the window without showing it.
                int style = GetWindowLong(form.Handle, -20);
                int wanted = VisualNumberOverlay.WS_EX_NOACTIVATE | VisualNumberOverlay.WS_EX_TRANSPARENT | VisualNumberOverlay.WS_EX_TOOLWINDOW | VisualNumberOverlay.WS_EX_LAYERED | VisualNumberOverlay.WS_EX_TOPMOST;
                Expect((style & wanted) == wanted, "style " + style.ToString("X"));
                Expect(!form.Visible, "shown");
            }
            foreach (string s in new[] { "reading_wechat", "reading_browser", "reading_screen", "switching_app" }) Expect(BubbleWindow.KeepsNumbers(s), "numbers lost in " + s);
            foreach (string s in new[] { "standby", "command_palette", "toast", "preview_wechat_draft", "listening", "reading_orca_chat" }) Expect(!BubbleWindow.KeepsNumbers(s), "numbers left in " + s);
        }

        private static void BadgesOnRows() {
            // Left of the primary screen, so negative places are covered.
            var layer = LayerOf(new ListPicture { ScrolledDip = 30 }, new Point(-2000, 40));
            Expect(layer.Marks.Count >= 8, "rows " + layer.Marks.Count);
            using (var picture = VisualNumberOverlay.Draw(layer)) {
                foreach (var m in layer.Marks) {
                    var b = VisualNumberOverlay.BadgeOf(m, layer);
                    var row = new RectangleF(m.Place.X + 2000, m.Place.Y - 40, m.Place.Width, m.Place.Height);
                    Expect(row.Contains(b), "badge " + m.Number + " outside its row");
                    Expect(picture.GetPixel((int)b.X + 3, (int)(b.Y + b.Height / 2)).A > 200, "badge " + m.Number + " not drawn");
                }
                Expect(picture.GetPixel(picture.Width - 5, 5).A == 0 && picture.GetPixel(700, 500).A == 0, "layer is not clear elsewhere");
            }
            Expect(layer.Find(1).Number == 1 && layer.Find(layer.Marks.Count + 1) == null, "find");
            Expect(!VisualNumberOverlay.SamePlace(new Rectangle(0, 0, 9, 9), new Rectangle(0, 4, 9, 9)) && VisualNumberOverlay.SamePlace(new Rectangle(0, 0, 9, 9), new Rectangle(1, 2, 9, 9)), "same place");
        }

        private static UiaElementScanner.Item Item(string name, int x, int y, int w = 60, int h = 20, bool page = false) {
            return new UiaElementScanner.Item { Name = name, Place = new Rectangle(x, y, w, h), InPage = page };
        }

        private static UiaElementScanner.Item Button(string name) { return new UiaElementScanner.Item { Name = name, IsButton = true }; }

        private static void ElementsPicked() {
            foreach (string bad in new[] { "发送", "立即支付", "删除聊天", "提交订单", "Send", "Pay now", "Delete", "关闭", "Minimize" }) Expect(UiaElementScanner.IsDangerous(bad), "allowed " + bad);
            foreach (string good in new[] { "Display", "Payload docs", "查看详情", "下一页", "关闭提示", "Senders" }) Expect(!UiaElementScanner.IsDangerous(good) && UiaElementScanner.MayClick(Button(good)), "refused " + good);
            foreach (string bad in new[] {
                "发布", "发表", "确定", "确认", "同意", "批准", "通过", "移除", "清除", "退出登录", "解散群聊", "去结算", "转发", "回复", "同意并继续",
                "Post", "Publish", "OK", "Confirm", "Merge", "Merge pull request", "Deploy", "Approve", "Place order", "Sign out", "Yes", "", "  "
            }) {
                Expect(!UiaElementScanner.MayClick(Button(bad)), "allowed the button " + bad);
                Expect(!UiaElementScanner.MayClick(new UiaElementScanner.Item { Name = bad, IsLink = true }), "allowed the link " + bad);
            }
            foreach (string good in new[] { "环保条例草案昨日获得表决通过并公布", "How to write a blog post that people read" }) Expect(UiaElementScanner.MayClick(new UiaElementScanner.Item { Name = good, IsLink = true }), "refused the headline " + good);
            Expect(UiaElementScanner.MayClick(new UiaElementScanner.Item { IsEdit = true }) && UiaElementScanner.MayClick(new UiaElementScanner.Item()), "unnamed field or row");
            // The same button under another name, or somewhere else.
            var mark = new NumberMark { Number = 1, Name = "下一步", Place = new Rectangle(10, 10, 60, 20) };
            Expect(VisualNumberOverlay.IsSame(mark, mark.Place, "下一步") && !VisualNumberOverlay.IsSame(mark, mark.Place, "发送") && !VisualNumberOverlay.IsSame(mark, mark.Place, null)
                && !VisualNumberOverlay.IsSame(mark, new Rectangle(10, 20, 60, 20), "下一步") && !VisualNumberOverlay.IsUntouched(mark), "changed button");
            // Numbers of a scan the user has not seen yet.
            NumberLayer seen = new NumberLayer(), later = new NumberLayer();
            var click = new PlanStepDto { Tool = "click_number", Value = "2" };
            Func<NumberLayer, NumberLayer, string> clicked = (now, shown) => {
                try {
                    DesktopPlanRunner.RequireSeen(click, now, shown);
                    return "";
                } catch (SwitchStopException stop) {
                    return stop.Status;
                }
            };
            Expect(clicked(seen, seen) == "" && clicked(later, seen) == "numbers_changed" && clicked(later, null) == "numbers_changed", "unseen numbers");
            var frame = Item("工具栏", 0, 0);
            var picked = UiaElementScanner.Pick(new List<UiaElementScanner.Item> { frame, Item("二", 200, 100, page: true), Item("一", 10, 102, page: true), Item("发送", 10, 200, page: true) }, 1);
            Expect(string.Join(",", picked.Select(p => p.Name)) == "一,二", "page: " + string.Join(",", picked.Select(p => p.Name)));
            // A list row around its only link, and the same button twice.
            picked = UiaElementScanner.Pick(new List<UiaElementScanner.Item> { Item("行", 0, 0, 100, 30), Item("链接", 5, 5, 80, 20), Item("按钮", 300, 0), Item("按钮", 301, 1) }, 1);
            Expect(picked.Count == 2 && picked[0].Name == "链接", "duplicates: " + picked.Count);
            Expect(UiaElementScanner.Pick(Enumerable.Range(0, 80).Select(i => Item("按钮" + i, i % 8 * 100, i / 8 * 40)).ToList(), 1).Count == UiaElementScanner.MaxMarks, "limit");
            var window = new Rectangle(0, 0, 1000, 800);
            Expect(UiaElementScanner.Fits(new Rectangle(10, 10, 50, 20), window, 1) && !UiaElementScanner.Fits(new Rectangle(0, 0, 1000, 700), window, 1)
                && !UiaElementScanner.Fits(new Rectangle(990, 10, 80, 20), window, 1) && !UiaElementScanner.Fits(new Rectangle(10, 10, 4, 4), window, 1), "fits");
        }

        private static Bitmap Chat(bool active, string title) {
            return ControlSelfTest.DrawChat(ControlSelfTest.Normal, ControlSelfTest.NormalSend, active, true, active ? "好的" : "", 0, false, title);
        }

        private static void BrightButton() {
            using (var idle = Chat(false, "张三"))
            using (var active = Chat(true, "张三")) {
                Expect(WeChatComposeBridge.IsBrightGreen(active, ControlSelfTest.NormalSend), "bright button missed");
                Expect(!WeChatComposeBridge.IsBrightGreen(idle, ControlSelfTest.NormalSend), "pale button accepted");
                Expect(!WeChatComposeBridge.IsBrightGreen(active, new Rectangle(700, 730, 102, 27)), "message bubble accepted");
            }
        }

        // Measured at 150% on Weixin 4.2.1.56 without a side panel: the pale label, and the pill once there is text.
        private static readonly Size Narrow = new Size(1092, 1099);
        private static readonly Rectangle NarrowSend = new Rectangle(943, 1028, 102, 27), Pill = new Rectangle(973, 1016, 72, 40);

        private static Bitmap NarrowChat(bool active, Action<Graphics> more = null, bool button = true, string title = "文件传输助手") {
            var image = ControlSelfTest.DrawChat(Narrow, NarrowSend, active, button, active ? "好的，明天见" : "", 0, false, title);
            if (more != null) using (var g = Graphics.FromImage(image)) more(g);
            return image;
        }

        private static string FindIn(Bitmap image, double scale = 1.5) {
            try {
                var send = WeChatChatLayout.FindSend(image, scale);
                return send == null ? "none" : send.Value == Pill ? "pill" : send.Value.ToString();
            } catch (SwitchStopException stop) {
                return stop.Status;
            }
        }

        private static void PillIsButton() {
            Expect(ControlSelfTest.PillOf(NarrowSend) == Pill, "picture differs from the measurement");
            using (var image = NarrowChat(true)) {
                var edge = image.GetPixel(Pill.X + 5, Pill.Y + 5);
                var middle = image.GetPixel(Pill.X + 36, Pill.Y + 20);
                Expect(edge.ToArgb() == Color.FromArgb(0, 185, 111).ToArgb() && middle.ToArgb() == Color.FromArgb(80, 207, 156).ToArgb(), "colours " + edge + middle);
                // What v7.0.0 had before: without a readable label there was no button at all.
                var area = new RectangleF(0.2f, 0.7f, 0.8f, 0.3f);
                var read = WeChatVision.ReadInk(image, area).Concat(WeChatVision.Read(image, area, false)).Concat(WeChatVision.Read(image, area, true));
                Expect(WeChatChatLayout.PickSend(read, image.Width, image.Height, 1.5) == null, "the label can be read, so the case proves nothing");
                Expect(FindIn(image) == "pill", "found " + FindIn(image));
                var layout = WeChatChatLayout.Find(image, 1.5);
                Expect(layout != null && layout.Send == Pill && layout.ChatLeft == 412, "layout");
                Expect(WeChatComposeBridge.IsBrightGreen(image, Pill) && WeChatComposeBridge.IsBrightGreen(image, NarrowSend), "not seen as active");
            }
            using (var image = NarrowChat(false)) {
                Expect(!WeChatComposeBridge.IsBrightGreen(image, Pill) && !WeChatComposeBridge.IsBrightGreen(image, NarrowSend), "empty chat seen as active");
            }
        }

        private static void PillKeepsPlaces() {
            using (var idle = NarrowChat(false))
            using (var active = NarrowChat(true)) {
                var a = WeChatChatLayout.Find(idle, 1.5);
                var b = WeChatChatLayout.Find(active, 1.5);
                Expect(a != null && b != null, "layout " + (a != null) + (b != null));
                if (a == null || b == null) return;
                WeChatSelfTest.Note("idle " + a.Send + a.History + a.Focus + a.Scroll + " pill " + b.Send + b.History + b.Focus + b.Scroll);
                Func<int, int, bool> near = (x, y) => Math.Abs(x - y) <= 4;
                Expect(a.ChatLeft == b.ChatLeft && near(a.ChatRight, b.ChatRight) && near(a.InputTop, b.InputTop) && a.PageNotches == b.PageNotches, "chat " + a.History + b.History);
                Expect(near(a.Focus.X, b.Focus.X) && near(a.Focus.Y, b.Focus.Y) && near(a.Scroll.X, b.Scroll.X) && near(a.Scroll.Y, b.Scroll.Y), "points " + a.Focus + b.Focus + a.Scroll + b.Scroll);
                Expect(b.Send.X - b.Focus.X >= 80 && b.Send.Y - b.Focus.Y >= 60, "too close to the pill " + b.Focus);
            }
            // The same button at other scalings, alone in an empty strip.
            foreach (double scale in new[] { 1.0, 1.25, 1.5, 1.75, 2.0, 2.5 }) {
                double k = scale / 1.5;
                using (var image = new Bitmap((int)(Narrow.Width * k), (int)(Narrow.Height * k)))
                using (var measured = NarrowChat(true)) {
                    using (var g = Graphics.FromImage(image)) {
                        g.InterpolationMode = System.Drawing.Drawing2D.InterpolationMode.HighQualityBicubic;
                        g.DrawImage(measured, 0, 0, image.Width, image.Height);
                    }
                    var layout = WeChatChatLayout.Find(image, scale);
                    Expect(layout != null && Math.Abs(layout.Send.X - Pill.X * k) <= 3 && Math.Abs(layout.Send.Right - Pill.Right * k) <= 3 && Math.Abs(layout.Send.Y - Pill.Y * k) <= 3,
                        "scale " + scale + " " + (layout == null ? "none" : layout.Send.ToString()));
                    Expect(layout == null || layout.Send.Y - layout.Focus.Y >= 60 && layout.Send.X - layout.Focus.X >= 80, "too close at " + scale);
                }
            }
        }

        private static void PillLookalikes() {
            Action<string, string, bool, bool, Action<Graphics>> check = (what, wanted, active, button, more) => {
                using (var image = NarrowChat(active, more, button)) {
                    string got = FindIn(image);
                    Expect(got == wanted, what + ": " + got);
                }
            };
            Func<int, int, int, int, Color, Action<Graphics>> block = (x, y, w, h, c) => g => {
                using (var b = new SolidBrush(c)) g.FillRectangle(b, x, y, w, h);
            };
            var green = Color.FromArgb(0, 185, 111);
            var bubble = Color.FromArgb(149, 236, 105);
            Action<Graphics, Rectangle, Color> bubbleAt = (g, r, c) => {
                using (var b = new SolidBrush(c)) g.FillRectangle(b, r);
                g.DrawLine(Pens.White, r.X + 10, r.Y + r.Height / 2, r.Right - 10, r.Y + r.Height / 2);
            };
            // Nothing but lookalikes: no button may be invented.
            check("pill among the messages", "none", false, false, g => ControlSelfTest.DrawPill(g, new Rectangle(900, 600, 72, 40)));
            check("pill just above the button row", "none", false, false, g => ControlSelfTest.DrawPill(g, new Rectangle(973, 960, 72, 40)));
            check("tall green picture that reaches into the row", "none", false, false, g => {
                bubbleAt(g, new Rectangle(900, 900, 72, 120), green);
                g.DrawLine(Pens.White, 910, 1000, 960, 1000);
            });
            check("green message bubble in the row", "none", false, false, g => bubbleAt(g, Pill, bubble));
            check("flat green block without a label", "none", false, false, block(Pill.X, Pill.Y, Pill.Width, Pill.Height, green));
            check("wide green bar", "none", false, false, g => bubbleAt(g, new Rectangle(700, 1016, 300, 40), green));
            check("small green dot", "none", false, false, g => bubbleAt(g, new Rectangle(973, 1020, 24, 24), green));
            check("pill in the chat list", "none", false, false, g => ControlSelfTest.DrawPill(g, new Rectangle(100, 1016, 72, 40)));
            check("pill in a chat list pulled wide", "none", false, false, g => ControlSelfTest.DrawPill(g, new Rectangle(330, 1016, 72, 40)));
            // The real button stays the only one beside them.
            check("messages above an active button", "pill", true, true, g => ControlSelfTest.DrawPill(g, new Rectangle(900, 600, 72, 40)));
            check("two active buttons", "two_send_buttons", true, true, g => ControlSelfTest.DrawPill(g, new Rectangle(700, 1016, 72, 40)));
            check("active beside idle", "two_send_buttons", false, true, g => ControlSelfTest.DrawPill(g, new Rectangle(600, 1016, 72, 40)));
        }

        /// <summary>The steps of the message card on drawn pictures, read by the same code as the real window.</summary>
        private sealed class DrawnDraft : IWeChatDraft, IWeChatChat {
            internal string Log = "", TitleAfterPaste = "文件传输助手";
            internal bool Text;
            internal Point Clicked;

            private Bitmap Picture() { return NarrowChat(Text, null, true, Text ? TitleAfterPaste : "文件传输助手"); }
            private void Do(string what) { Log += (Log.Length > 0 ? "," : "") + what; }

            public ChatView Look(TitleStamp expected) { using (var image = Picture()) return WeChatComposeBridge.ViewOf(image, 1.5, expected); }
            public bool HasText(WeChatChatLayout layout) { using (var image = Picture()) return WeChatComposeBridge.IsBrightGreen(image, layout.Send); }
            public void FocusInput(WeChatChatLayout layout) { Do("focus"); }
            public void BackupClipboard() { Do("backup"); }
            public void PasteDraft(string text) { Do("paste"); Text = true; }
            public void RestoreClipboard() { Do("restore"); }
            public void ClickSend(WeChatChatLayout layout) {
                Do("send");
                Clicked = new Point(layout.Send.X + layout.Send.Width / 2, layout.Send.Y + layout.Send.Height / 2);
                Text = false;
            }
            public void Pause(int ms) { }

            public WeChatChatLayout FindLayout() { using (var image = Picture()) return WeChatChatLayout.Find(image, 1.5); }
            public Rectangle? FindSend() { using (var image = Picture()) return WeChatChatLayout.FindSend(image, 1.5); }
            public void Click(Point at) { Do("click"); }
            public bool ScrollHistory(WeChatChatLayout layout, string direction) { Do(direction); return true; }

            internal string Deliver(ChatView seen, bool send) {
                try {
                    return WeChatComposeBridge.DeliverCore(this, seen, "文件传输助手", "好的，明天见", send);
                } catch (SwitchStopException stop) {
                    return stop.Status + " " + stop.Message;
                }
            }
        }

        private static void PillFlow() {
            var seen = new DrawnDraft().Look(null);
            Expect(seen.Title == "文件传输助手", "title " + seen.Title);
            var fill = new DrawnDraft();
            string got = fill.Deliver(seen, false);
            Expect(got == "已填入，未发送" && fill.Log == "backup,focus,paste,restore" && fill.Text, "fill " + got + " " + fill.Log);
            var send = new DrawnDraft();
            got = send.Deliver(seen, true);
            Expect(got == "已发送" && send.Log == "backup,focus,paste,restore,send" && send.Clicked == new Point(1009, 1036), "send " + got + " " + send.Log + send.Clicked);
            foreach (bool really in new[] { false, true }) {
                var other = new DrawnDraft { TitleAfterPaste = "示例研发群(12)" };
                got = other.Deliver(seen, really);
                Expect(got.StartsWith("not_sent", StringComparison.Ordinal) && other.Log == "backup,focus,paste,restore", "another chat " + got + " " + other.Log);
                var used = new DrawnDraft { Text = true };
                got = used.Deliver(seen, really);
                Expect(got.Contains("已有内容") && used.Log == "", "text in the box " + got + " " + used.Log);
            }
            foreach (string action in new[] { "focus", "up", "down", "bottom" }) {
                var chat = new DrawnDraft { Text = true };
                string status = "";
                try {
                    WeChatChatActions.RunCore(chat, action, (s, m) => status = s);
                } catch (SwitchStopException stop) {
                    status = stop.Status;
                }
                Expect(status == "ok" && chat.Log == (action == "focus" ? "click" : action), action + " with a draft: " + status);
            }
        }

        private static void TitlesDiffer() {
            using (var seen = Chat(false, "张三")) {
                var view = WeChatComposeBridge.ViewOf(seen, 1.5, null);
                Expect(view.Stamp != null, "no title");
                if (view.Stamp == null) return;
                using (var same = Chat(true, "张三")) Expect(view.Stamp.Matches(same, 412), "same title refused");
                foreach (string other in new[] { "张三丰", "张二", "李四", "张三(3)", "", "对方正在输入..." }) {
                    using (var image = Chat(true, other)) Expect(!view.Stamp.Matches(image, 412), "accepted " + other);
                }
            }
        }

        private static void ReadsDrawnChat() {
            foreach (string title in new[] { "张三", "示例研发群(12)", "文件传输助手" }) {
                foreach (bool active in new[] { false, true }) {
                    using (var image = Chat(active, title)) {
                        var clock = System.Diagnostics.Stopwatch.StartNew();
                        var view = WeChatComposeBridge.ViewOf(image, 1.5, null);
                        WeChatSelfTest.Note("look " + title + (active ? " active" : " idle") + ": " + clock.ElapsedMilliseconds + "ms");
                        Expect(view.Layout != null && WeChatComposeBridge.SameButton(ControlSelfTest.NormalSend, view.Layout.Send), "button " + title);
                        Expect(view.Readings.Contains(WeChatSearchLogic.Normalize(title)), title + " read as " + string.Join("|", view.Readings));
                    }
                }
            }
        }

        private sealed class FakeDraft : IWeChatDraft {
            internal string Title = "张三", TitleAfterPaste, Log = "", Text = "";
            internal bool PasteWorks = true, SendWorks = true, SameLook = true, ButtonMoves;
            internal string StopAt = "", StopStatus = "focus_lost";
            private bool _pasted;

            private void Do(string what) {
                if (what == StopAt) throw new SwitchStopException(StopStatus, "停止");
                Log += (Log.Length > 0 ? "," : "") + what;
            }

            public ChatView Look(TitleStamp expected) {
                string title = _pasted && TitleAfterPaste != null ? TitleAfterPaste : Title;
                var send = ControlSelfTest.NormalSend;
                if (ButtonMoves && _pasted) send.Offset(0, -60);
                return new ChatView {
                    Title = title, Readings = { title }, Stamp = new TitleStamp(), LooksTheSame = SameLook,
                    Layout = title.Length == 0 ? null : WeChatChatLayout.From(send, 412, 1626, 1099, 1.5)
                };
            }

            public bool HasText(WeChatChatLayout layout) { return Text.Length > 0; }
            public void FocusInput(WeChatChatLayout layout) { Do("focus"); }
            public void BackupClipboard() { Do("backup"); }
            public void PasteDraft(string text) {
                Do("paste");
                _pasted = true;
                if (PasteWorks) Text = text;
            }
            public void RestoreClipboard() { Do("restore"); }
            public void ClickSend(WeChatChatLayout layout) {
                Do("send");
                if (SendWorks) Text = "";
            }
            public void Pause(int ms) { }

            internal string Deliver(bool send, string recipient = "张三") {
                try {
                    return "ok:" + WeChatComposeBridge.DeliverCore(this, new FakeDraft().Look(null), recipient, "好的，明天见", send);
                } catch (SwitchStopException stop) {
                    return stop.Status;
                }
            }
        }

        private static void DraftFlow() {
            var probe = new FakeDraft();
            Expect(WeChatComposeBridge.ProbeCore(probe).Title == "张三" && probe.Log == "", "probe did " + probe.Log);
            var f = new FakeDraft();
            Expect(f.Deliver(false) == "ok:已填入，未发送" && f.Log == "backup,focus,paste,restore" && f.Text == "好的，明天见", "fill " + f.Log);
            foreach (var wrong in new[] { new FakeDraft { TitleAfterPaste = "李四" }, new FakeDraft { TitleAfterPaste = "" }, new FakeDraft { ButtonMoves = true } }) {
                Expect(wrong.Deliver(false) == "not_sent" && wrong.Log == "backup,focus,paste,restore", "filled into another chat " + wrong.Log);
            }
            f = new FakeDraft();
            Expect(f.Deliver(true) == "ok:已发送" && f.Log == "backup,focus,paste,restore,send", "send " + f.Log);
        }

        private static void DraftDoubts() {
            Action<string, FakeDraft, string, string> check = (what, f, wanted, log) => {
                string got = f.Deliver(true);
                Expect(got == wanted && f.Log == log, what + ": " + got + " " + f.Log);
            };
            const string untouched = "", pasted = "backup,focus,paste,restore";
            check("other chat", new FakeDraft { Title = "李四" }, "not_sent", untouched);
            check("similar picture", new FakeDraft { SameLook = false }, "not_sent", untouched);
            check("no chat", new FakeDraft { Title = "" }, "not_sent", untouched);
            check("input box in use", new FakeDraft { Text = "别的内容" }, "not_sent", untouched);
            check("paste lost", new FakeDraft { PasteWorks = false }, "not_sent", pasted);
            check("chat changed after the paste", new FakeDraft { TitleAfterPaste = "李四" }, "not_sent", pasted);
            check("button moved", new FakeDraft { ButtonMoves = true }, "not_sent", pasted);
            check("focus lost before the paste", new FakeDraft { StopAt = "paste" }, "not_sent", "backup,focus,restore");
            check("covered button", new FakeDraft { StopAt = "send", StopStatus = "covered" }, "not_sent", pasted);
            check("half a click", new FakeDraft { StopAt = "send", StopStatus = "input_blocked" }, "unknown", pasted);
            check("nothing seen after the click", new FakeDraft { SendWorks = false }, "unknown", pasted + ",send");
            Expect(new FakeDraft().Deliver(true, "李四") == "not_sent", "recipient that was never shown");
            string stopped = "";
            try {
                WeChatComposeBridge.DeliverCore(new FakeDraft(), null, "张三", "好的", true);
            } catch (SwitchStopException stop) {
                stopped = stop.Status;
            }
            Expect(stopped == "not_sent", "send without a look");
        }

        private sealed class FakeBrowser : IBrowserFrame {
            internal string Log = "", Bar = "https://example.com/old", Front = "";
            internal bool TabWorks = true, PasteWorks = true;
            /// <summary>The cursor leaves the address bar while the key waits for free hands.</summary>
            internal string LeaveAfter = "", BarLostBefore = "";

            private void Do(string what) {
                Log += (Log.Length > 0 ? "," : "") + what;
                if (what == LeaveAfter) Front = "other";
            }

            private void Wait(string what) { if (what == BarLostBefore) Bar = null; }

            public void RequireFront() { if (Front != "") throw new SwitchStopException("focus_lost", ""); }
            public void NewTab() {
                Do("tab");
                if (TabWorks) Bar = "";
            }
            public void GoToAddressBar() { Do("bar"); }
            public string AddressText() { return Bar; }
            public void BackupClipboard() { Do("backup"); }
            public void Paste(string text) {
                Wait("paste");
                BrowserNavBridge.RequireBar(this, t => t.Length == 0);
                Do("paste");
                if (PasteWorks) Bar = text;
            }
            public void RestoreClipboard() { Do("restore"); }
            public void Confirm(string typed) {
                Wait("confirm");
                BrowserNavBridge.RequireBar(this, t => BrowserNavBridge.SameAddress(t, typed));
                Do("confirm");
            }
            public void Pause(int ms) { }

            internal string Go(string text) {
                try {
                    BrowserNavBridge.NavigateCore(this, text);
                    return "ok";
                } catch (SwitchStopException stop) {
                    return stop.Status;
                }
            }
        }

        private static void PageFlow() {
            var f = new FakeBrowser();
            Expect(f.Go("https://example.com/") == "ok" && f.Log == "tab,backup,paste,confirm,restore", f.Log);
            f = new FakeBrowser { TabWorks = false };
            Expect(f.Go("https://example.com/") == "address_bar" && f.Log == "tab,bar", "the old page would be replaced: " + f.Log);
            f = new FakeBrowser { PasteWorks = false };
            Expect(f.Go("? 示例") == "address_bar" && f.Log == "tab,backup,paste,restore", "unchecked text: " + f.Log);
            f = new FakeBrowser { LeaveAfter = "paste" };
            Expect(f.Go("? 示例") == "focus_lost" && !f.Log.Contains("confirm") && f.Log.EndsWith("restore", StringComparison.Ordinal), "another window: " + f.Log);
            f = new FakeBrowser { BarLostBefore = "confirm" };
            Expect(f.Go("? 示例") == "address_bar" && f.Log == "tab,backup,paste,restore", "cursor in the page: " + f.Log);
            f = new FakeBrowser { BarLostBefore = "paste" };
            Expect(f.Go("? 示例") == "address_bar" && f.Log == "tab,backup,restore", "cursor in the page before the paste: " + f.Log);
            f = new FakeBrowser { LeaveAfter = "tab" };
            Expect(f.Go("? 示例") == "focus_lost" && !f.Log.Contains("confirm"), "another window: " + f.Log);
        }

        private static void WebAddresses() {
            foreach (string good in new[] { "https://example.com", "http://example.com/a?b=c#d", "https://例子.中国/" }) Expect(BrowserNavBridge.IsWebAddress(good), "refused " + good);
            foreach (string bad in new[] { "", null, "example.com", "file:///x", "javascript:alert(1)", "chrome://settings", "https://", "https://example.com/\nx", "ms-settings:privacy" }) {
                Expect(!BrowserNavBridge.IsWebAddress(bad), "accepted " + bad);
            }
            Expect(BrowserNavBridge.OneLine(" a\nb\t") == "a b", "one line");
            Expect(BrowserNavBridge.SameAddress("example.com", "https://example.com/") && !BrowserNavBridge.SameAddress("example.com/x", "https://example.com/")
                && !BrowserNavBridge.SameAddress("", "https://") && !BrowserNavBridge.SameAddress("? 示例", "? 示例二"), "same address");
        }

        private const BindingFlags Hidden = BindingFlags.NonPublic | BindingFlags.Instance;

        private static T Field<T>(object owner, string name) { return (T)owner.GetType().GetField(name, Hidden).GetValue(owner); }

        private static void Call(object owner, string method, params object[] args) { owner.GetType().GetMethod(method, Hidden).Invoke(owner, args); }

        /// <summary>Calls everything that talks to the core while it is away, with made-up keys and messages, and reads the log.</summary>
        private static void NothingLeaks() {
            const string secret = "FAKE-SECRET-";
            string before = Environment.GetEnvironmentVariable("ORCAVOICE_HOME");
            string home = System.IO.Path.Combine(System.IO.Path.GetTempPath(), "orcavoice-selftest-" + Guid.NewGuid().ToString("N"));
            try {
                Environment.SetEnvironmentVariable("ORCAVOICE_HOME", home);
                var ipc = new CoreIpcClient("");
                int calls = 0;
                foreach (var m in typeof(CoreIpcClient).GetMethods(BindingFlags.Public | BindingFlags.Instance | BindingFlags.DeclaredOnly).Where(m => m.Name.StartsWith("Send", StringComparison.Ordinal))) {
                    // The name of a plain command is what the log is for.
                    if (m.Name == "SendCommand") continue;
                    var args = m.GetParameters().Select(p => p.ParameterType == typeof(string) ? secret + p.Name
                        : p.ParameterType == typeof(AsrSettings) ? new AsrSettings { ApiKey = secret + "asr", BaseUrl = secret + "url", Model = secret + "model" }
                        : p.ParameterType == typeof(OrcaBridgeResult) ? new OrcaBridgeResult { Detail = secret + "detail" }
                        : p.ParameterType.IsValueType ? Activator.CreateInstance(p.ParameterType) : null).ToArray();
                    object sent = m.Invoke(ipc, args);
                    Expect(!(sent is bool) || !(bool)sent, m.Name + " claims to have sent");
                    calls++;
                }
                Expect(calls > 20, "only " + calls + " messages tried");
                Call(ipc, "DispatchLine", "{\"event\":\"state\",\"pending_prompt\":" + secret + "}");

                var settings = new SettingsWindow(ipc) { AllowRealClose = true };
                Call(settings, "SetEngineMode", true);
                Field<System.Windows.Controls.TextBox>(settings, "_urlBox").Text = "https://example.com/v1";
                Field<System.Windows.Controls.ComboBox>(settings, "_modelCombo").Text = "example";
                var key = Field<System.Windows.Controls.PasswordBox>(settings, "_keyBox");
                var asrKey = Field<System.Windows.Controls.PasswordBox>(settings, "_asrKeyBox");
                key.Password = secret + "llm";
                asrKey.Password = secret + "asr";
                foreach (var save in new[] {
                    new[] { "SaveCloudSettings", "_cloudStatusBlock" }, new[] { "SaveHotkeySetting", "_hotkeyStatusBlock" }, new[] { "SaveContinuousListenSetting", "_continuousStatusBlock" }
                }) {
                    Call(settings, save[0]);
                    string said = Field<System.Windows.Controls.TextBlock>(settings, save[1]).Text;
                    Expect(said.StartsWith("保存失败", StringComparison.Ordinal), save[0] + " said " + said);
                }
                Field<System.Windows.Controls.TextBox>(settings, "_asrUrlBox").Text = "https://example.com/v1";
                Field<System.Windows.Controls.TextBox>(settings, "_asrModelBox").Text = "example-asr";
                Call(settings, "SetAsrMode", true);
                var testButton = Field<System.Windows.Controls.Button>(settings, "_asrTestBtn");
                Func<string> testSays = () => Field<System.Windows.Controls.TextBlock>(settings, "_asrTestStatus").Text;
                Call(settings, "TestAsr");
                Expect(testSays().StartsWith("没有测试", StringComparison.Ordinal) && testButton.IsEnabled, "speech test without a core said " + testSays());
                settings.ApplyAsrTest(new CloudTestDto { Ok = true, LatencyMs = 12 });
                Expect(testSays().Contains("可用（12 ms）"), "speech test said " + testSays());
                settings.ApplyAsrTest(new CloudTestDto { Ok = false, Message = "示例原因" });
                Expect(testSays() == "测试失败：示例原因", "speech test said " + testSays());
                Expect(key.Password == secret + "llm" && asrKey.Password == secret + "asr", "typed keys were thrown away");
                settings.Close();

                var bubble = new BubbleWindow(ipc, null);
                bubble.ApplyState(new StateDto { State = "preview_wechat_draft", Epoch = 1, WechatRecipient = secret + "name", PendingPrompt = secret + "draft" });
                foreach (string action in new[] { "send", "fill", "redo" }) Call(bubble, "RunDraftAction", action);
                Call(bubble, "ContinueDraft", Field<System.Windows.Controls.TextBox>(bubble, "_draftBox"), Field<VoiceCaptionBar>(bubble, "_draftCaptionBar"));
                bubble.Close();

                string log = string.Concat(System.IO.Directory.GetFiles(System.IO.Path.Combine(home, "logs")).Select(f => System.IO.File.ReadAllText(f)));
                Expect(log.Contains("not sent: update_settings") && log.Contains("not sent: draft_action") && log.Contains("not sent: test_cloud_connection") && log.Contains("not sent: test_asr_connection"), "commands are not named");
                Expect(!log.Contains(secret) && !log.Contains("{"), "content in the log: " + log.Split('\n').FirstOrDefault(l => l.Contains(secret) || l.Contains("{")));
            } finally {
                Environment.SetEnvironmentVariable("ORCAVOICE_HOME", before);
                if (System.IO.Directory.Exists(home)) System.IO.Directory.Delete(home, true);
            }
        }

        private static void PlanIsParsed() {
            var dict = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(
                "{\"event\":\"run_plan\",\"epoch\":7,\"app\":\"wechat\",\"steps\":[{\"tool\":\"focus_app\",\"value\":\"notes\",\"pane\":\"\",\"target\":"
                + "{\"id\":\"notes\",\"label\":\"记事本\",\"aliases\":[],\"processes\":[\"notepad\"],\"window_classes\":[],\"window_titles\":[\"* - x\"]}},"
                + "{\"tool\":\"scroll_region\",\"value\":\"down\",\"pane\":\"left\",\"target\":null}]}");
            var plan = CoreIpcClient.ParsePlan(dict);
            Expect(plan.Epoch == 7 && plan.App == "wechat" && plan.Steps.Count == 2, "head");
            Expect(plan.Steps[0].Target.TargetId == "notes" && plan.Steps[0].Target.Processes[0] == "notepad" && plan.Steps[0].Target.WindowTitles.Length == 1, "target");
            Expect(plan.Steps[1].Pane == "left" && plan.Steps[1].Value == "down" && plan.Steps[1].Target == null, "step");
            Expect(DesktopPlanRunner.AppOf("weixin") == "wechat" && DesktopPlanRunner.AppOf("msedge") == "browser" && DesktopPlanRunner.AppOf("notepad") == "screen" && DesktopPlanRunner.AppOf("") == "", "front program");
        }

        /// <summary>
        /// Looks through the compiled code of everything that can press a key for the number 13, as a named
        /// constant and as `ldc.i4.s 13` or `ldc.i4 13`.
        /// </summary>
        private static void NoConfirmKey() {
            var guarded = new[] { "WeChat", "NativeInput", "WheelScroll", "AppWindowBridge", "BrowserTab", "TabFinder", "UiNode", "Office", "Desktop", "Uia", "Clipboard", "TitleStamp", "ChatView", "VisualNumber" };
            int methods = 0;
            foreach (var type in typeof(DesktopSelfTest).Assembly.GetTypes()) {
                var outer = type;
                while (outer.DeclaringType != null) outer = outer.DeclaringType;
                if (outer.Name.EndsWith("SelfTest", StringComparison.Ordinal) || !guarded.Any(g => outer.Name.StartsWith(g, StringComparison.Ordinal))) continue;
                Expect(!HasThirteen(type, ref methods), "13 in " + type.Name);
            }
            Expect(methods > 150, "only " + methods + " methods searched");
            WeChatSelfTest.Note("searched methods: " + methods);
            Expect(typeof(BrowserNavBridge).GetNestedTypes(BindingFlags.NonPublic).Concat(new[] { typeof(BrowserNavBridge) }).Any(t => HasThirteen(t, ref methods)), "the search finds nothing at all");
        }

        private static bool HasThirteen(Type type, ref int methods) {
            const BindingFlags all = BindingFlags.Public | BindingFlags.NonPublic | BindingFlags.Static | BindingFlags.Instance | BindingFlags.DeclaredOnly;
            bool found = type.GetFields(all).Any(f => f.IsLiteral && f.FieldType != typeof(string) && !f.FieldType.IsEnum && Convert.ToDouble(f.GetRawConstantValue()) == 13);
            foreach (var m in type.GetMethods(all).Cast<MethodBase>().Concat(type.GetConstructors(all))) {
                var body = m.GetMethodBody();
                if (body == null) continue;
                methods++;
                byte[] il = body.GetILAsByteArray();
                for (int i = 0; i + 1 < il.Length; i++) {
                    // Next to a loaded string (0x72) it is the position in a list of words.
                    bool position = i + 2 < il.Length && il[i + 2] == 0x72 || i >= 5 && il[i - 5] == 0x72;
                    if (il[i] == 0x1F && il[i + 1] == 13 && !position) found = true;
                    if (il[i] == 0x20 && i + 4 < il.Length && BitConverter.ToInt32(il, i + 1) == 13) found = true;
                }
            }
            return found;
        }
    }
}
