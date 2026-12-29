using System;
using System.Collections.Generic;
using System.Drawing;
using System.IO;
using System.Linq;
using System.Text;
using Forms = System.Windows.Forms;

namespace OrcaVoiceV5 {
    /// <summary>
    /// `OrcaVoice.exe --selftest-wechat [report.txt]`: runs the contact flow against a fake WeChat and the
    /// OCR against drawn images. Touches no window, no key, no mouse and not the real clipboard.
    /// </summary>
    internal static class WeChatSelfTest {
        private static readonly StringBuilder Report = new StringBuilder();
        private static int _failed;

        internal static int Run(string reportPath) {
            _failed = 0;
            Case("flow: visible chat row is clicked, nothing typed", () => {
                var f = new FakeWeChat { Sessions = { "李四", "张三" } };
                Expect(f.Open("张三") == "ok", f.Status);
                Expect(f.Log == "click:张三", f.Log);
            });
            Case("flow: chat already open needs no input", () => {
                var f = new FakeWeChat { Title = "示例研发群（12）" };
                Expect(f.Open("示例研发群") == "ok" && f.Log == "", f.Status + f.Log);
            });
            Case("flow: search, paste, click exact row, clipboard restored before the row click", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三", "张三丰", "聊天记录", "张三" } };
                Expect(f.Open("张三") == "ok", f.Status);
                Expect(f.Log == "backup,click:搜索,paste,restore,click:张三", f.Log);
            });
            Case("flow: same name in two sections is refused", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三", "群聊", "张三(3)" } };
                Expect(f.Open("张三") == "ambiguous", f.Status);
                Expect(f.Log == "backup,click:搜索,paste,restore,cancel", f.Log);
            });
            Case("flow: only chat records or web results match", () => {
                foreach (string header in new[] { "聊天记录", "搜一搜", "公众号", "包含：张三" }) {
                    var f = new FakeWeChat { Results = { header, "张三" } };
                    Expect(f.Open("张三") == "not_found", header + f.Status);
                    Expect(f.Log.EndsWith("restore,cancel", StringComparison.Ordinal), f.Log);
                }
            });
            Case("flow: near names never match", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三丰", "小张三", "张 三 (2)" } };
                Expect(f.Open("张三") == "not_found", f.Status);
            });
            Case("flow: no search box means no input at all", () => {
                var f = new FakeWeChat { BoxLabel = "搜一下", Results = { "联系人", "张三" } };
                Expect(f.Open("张三") == "search_box_missing" && f.Log == "", f.Status + f.Log);
            });
            Case("flow: cursor elsewhere stops before the paste", () => {
                var f = new FakeWeChat { CursorOk = false };
                Expect(f.Open("张三") == "search_unverified" && f.Log == "backup,click:搜索,restore", f.Status + f.Log);
            });
            Case("flow: paste that never shows up stops without any further input", () => {
                var f = new FakeWeChat { PasteWorks = false, Results = { "联系人", "张三" } };
                Expect(f.Open("张三") == "search_unverified" && f.Log == "backup,click:搜索,paste,restore", f.Status + f.Log);
            });
            Case("flow: wrong chat title is never reported as success", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三" }, OpensInstead = "李四" };
                Expect(f.Open("张三") == "title_unverified", f.Status);
            });
            Case("flow: a list that keeps moving is never clicked", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三" }, Moving = true };
                Expect(f.Open("张三") == "not_found" && !f.Log.Contains("click:张三"), f.Status + f.Log);
            });
            Case("flow: clipboard that cannot be saved stops first", () => {
                var f = new FakeWeChat { BackupWorks = false };
                Expect(f.Open("张三") == "clipboard_busy" && f.Log == "", f.Status + f.Log);
            });
            Case("flow: a covered result row leaves no text behind", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三" }, RowCovered = true };
                Expect(f.Open("张三") == "covered" && f.Log.EndsWith("restore,cancel", StringComparison.Ordinal), f.Status + f.Log);
                Expect(!f.Message.Contains("清空"), f.Message);
            });
            Case("flow: text that cannot be cleared is mentioned", () => {
                var f = new FakeWeChat { Results = { "搜一搜" }, CancelWorks = false };
                Expect(f.Open("张三") == "not_found" && f.Message.Contains("请清空微信搜索框"), f.Status + f.Message);
                f = new FakeWeChat { BoxLabel = "李工" };
                Expect(f.Open("张三") == "search_box_missing" && f.Message.Contains("清空"), f.Status + f.Message);
            });
            Case("flow: a timeout or a cancellation in the results clears the box exactly once", () => {
                foreach (string stop in new[] { "timeout", "cancelled" }) {
                    var f = new FakeWeChat { Results = { "搜一搜" }, StopInResults = stop };
                    Expect(f.Open("张三") == stop && f.Log == "backup,click:搜索,paste,restore,cancel", f.Status + f.Log);
                    Expect(!f.Message.Contains("清空"), f.Message);
                    f = new FakeWeChat { Results = { "搜一搜" }, StopInResults = stop, CancelWorks = false };
                    Expect(f.Open("张三") == stop && f.Message.Contains("请清空微信搜索框") && f.Log.EndsWith("restore", StringComparison.Ordinal), f.Status + f.Log + f.Message);
                }
            });
            Case("flow: a timeout before the name was seen presses nothing and asks to clear the box", () => {
                var f = new FakeWeChat { StopAfterPaste = "timeout" };
                Expect(f.Open("张三") == "timeout" && f.Log == "backup,click:搜索,paste,restore" && f.Message.Contains("请清空微信搜索框"), f.Status + f.Log + f.Message);
            });
            Case("time: cleaning up is allowed after the budget and after a cancellation, never past the hard limit", () => {
                bool cancelled = false;
                var step = new SwitchStep(System.Diagnostics.Stopwatch.StartNew(), 700, () => cancelled, 600);
                System.Threading.Thread.Sleep(130);
                string status = "";
                try { step.Check(); } catch (SwitchStopException e) { status = e.Status; }
                Expect(status == "timeout", "budget " + status);
                Expect(step.WaitForCleanup(() => true, 100), "refused after the budget");
                cancelled = true;
                Expect(step.WaitForCleanup(() => true, 100), "refused after a cancellation");
                System.Threading.Thread.Sleep(520);
                Expect(!step.WaitForCleanup(() => true, 100), "allowed past the hard limit");
                Expect(WeChatContactBridge.HardTimeoutMs == 9000 && WeChatContactBridge.CleanupReserveMs > SwitchStep.ReserveMs, "limits");
            });
            Case("reading: Weixin 4.x is not asked for a tree it does not have", () => {
                Expect(WeChatLiveSurface.HidesContent("weixin", "") && WeChatLiveSurface.HidesContent("", "Qt51514QWindowIcon"), "asked");
                Expect(!WeChatLiveSurface.HidesContent("wechat", "WeChatMainWndForPC"), "older version not asked");
            });
            Case("reading: a hanging window walk is abandoned in time", () => {
                var clock = System.Diagnostics.Stopwatch.StartNew();
                Expect(WeChatLiveSurface.RunLimited(() => { System.Threading.Thread.Sleep(3000); return "late"; }, 100) == null, "late result used");
                Expect(clock.ElapsedMilliseconds < 1500, "waited " + clock.ElapsedMilliseconds);
                Expect(WeChatLiveSurface.RunLimited(() => "now", 1000) == "now", "lost result");
            });
            Case("flow: names without two readable characters are refused", () => {
                Expect(new FakeWeChat().Open("★") == "failed", "accepted");
            });
            Case("text: OCR spacing, width and brackets are ignored", () => {
                Expect(WeChatSearchLogic.Normalize("示 例 Ｄemo（1 2）★") == "示例demo12", WeChatSearchLogic.Normalize("示 例 Ｄemo（1 2）★"));
            });
            Case("window titles: suffix pattern", () => {
                string[] wanted = { "* - WPS Office", "WPS Office" };
                Expect(AppWindowBridge.Matches(wanted, "示例.docx - WPS Office"), "suffix");
                Expect(!AppWindowBridge.Matches(wanted, "WPS云盘") && !AppWindowBridge.Matches(wanted, "KLiteMainWindowShadowBorder"), "helper");
                Expect(!AppWindowBridge.Matches(new[] { "*" }, "x"), "bare star");
            });
            Case("clipboard: privacy markers and text survive the copy", () => {
                var src = new Forms.DataObject();
                src.SetData(Forms.DataFormats.UnicodeText, "示例");
                src.SetData("ExcludeClipboardContentFromMonitorProcessing", new MemoryStream(new byte[4]));
                var copy = ClipboardBackup.Copy(src);
                Expect(copy != null && (string)copy.GetData(Forms.DataFormats.UnicodeText) == "示例", "text");
                Expect(copy.GetDataPresent("ExcludeClipboardContentFromMonitorProcessing"), "marker");
                Expect(!copy.GetDataPresent("CanUploadToCloudClipboard"), "invented marker");
            });
            Case("text: exactly one magnifier character is dropped", MagnifierIsDropped);
            Case("flow: web results above the right section do not hide it", () => {
                var f = new FakeWeChat { Title = "李四", BoxLabel = "0搜索", BoxPrefix = "0",
                    Results = { "搜索网络结果", "文件传输助手", "功能", "文件传输助手", "聊天记录", "文件传输助手" } };
                Expect(f.Open("文件传输助手") == "ok", f.Status);
                Expect(f.Log == "backup,click:0搜索,paste,restore,click:文件传输助手" && f.ClickedRow == 3, f.Log + f.ClickedRow);
            });
            Case("results: sections switch on and off, and a suggestion never opens one", SectionsSwitch);
            Case("results: a list that moved before the click is read again once", () => {
                var f = new FakeWeChat { Results = { "联系人", "张三" }, MovedClicks = 1 };
                Expect(f.Open("张三") == "ok", f.Status);
                f = new FakeWeChat { Results = { "联系人", "张三" }, MovedClicks = 2 };
                Expect(f.Open("张三") == "results_moved" && !f.Log.Contains("click:张三"), f.Status + f.Log);
            });
            Case("log: the diagnosis names fixed headers only", () => {
                var lines = Rows("搜索网络结果", "示例研发群", "联系人", "李四", "聊天记录", "张三");
                string text = WeChatSearchLogic.Describe(lines, RealBox(), "张三");
                Expect(text == "rows=6 headers=[搜索网络结果-,联系人+,聊天记录-] target_seen=True target_under=[聊天记录-]", text);
            });
            Case("dropdown: place, conversion and chat title as measured on Weixin 4.2", DropdownGeometry);
            Case("flow: a speaker with the wanted name in the open group is not the chat title", () => {
                var f = new FakeWeChat { Title = "示例研发群（12）", Speaker = "张三", Results = { "联系人", "张三" }, OpensInstead = "示例研发群（12）" };
                Expect(f.Open("张三") == "title_unverified" && f.Log.EndsWith("click:张三", StringComparison.Ordinal), f.Status + f.Log);
            });
            Case("ocr: names at the top of the messages are not the chat title, in tall windows too", OcrSpeakerIsNoTitle);
            Case("ocr: separate results window with web results first", OcrReadsDropdown);
            Case("ocr: finds the search box and section rows at the drawn place", OcrFindsDrawnText);
            ControlSelfTest.AddCases();
            return Finish(reportPath);
        }

        /// <summary>Shared by both self-tests: writes the report and gives the exit code.</summary>
        internal static int Finish(string reportPath) {
            Report.AppendLine(_failed == 0 ? "PASS" : "FAIL " + _failed);
            if (!string.IsNullOrEmpty(reportPath)) File.WriteAllText(reportPath, Report.ToString(), new UTF8Encoding(false));
            return _failed == 0 ? 0 : 1;
        }

        /// <summary>The search box and rows at the places measured on a real Weixin 4.2.1.56 window.</summary>
        private static ScreenLine RealBox() { return new ScreenLine { Text = "0搜索", X = 0.0921, Y = 0.0678, W = 0.0461, H = 0.0168 }; }

        private static List<ScreenLine> Rows(params string[] texts) {
            return texts.Select((t, i) => new ScreenLine {
                Text = t, X = WeChatSearchLogic.IsHeaderText(t) ? 0.0843 : 0.1248, Y = 0.11 + i * 0.05, W = 0.046, H = 0.017
            }).ToList();
        }

        private static void MagnifierIsDropped() {
            var box = RealBox();
            foreach (string ok in new[] { "搜索", "0搜索", "O搜索", "o 搜索", "Q搜索", "○搜索", "◎搜索", "●搜索", "◯搜索", "🔍搜索" }) {
                var line = RealBox();
                line.Texts[0] = ok;
                Expect(WeChatSearchLogic.FindSearchBox(new[] { line }) != null, ok);
            }
            foreach (string bad in new[] { "10搜索", "00搜索", "1搜索", "搜索0", "0搜索张三", "0", "0搜" }) {
                var line = RealBox();
                line.Texts[0] = bad;
                Expect(WeChatSearchLogic.FindSearchBox(new[] { line }) == null, "accepted " + bad);
            }
            Func<string, string, bool> shows = (text, name) => {
                var line = RealBox();
                line.Texts[0] = text;
                return WeChatSearchLogic.SearchBoxShows(new[] { line }, box, name);
            };
            Expect(shows("0文件传输助手", "文件传输助手") && shows("O微信团队", "微信团队") && shows("OPPO群", "OPPO群"), "typed name");
            Expect(!shows("10微信团队", "微信团队") && !shows("0微信团队2", "微信团队") && !shows("0张三", "张三丰"), "loose match");
            // Only the search box has a magnifier: everywhere else the character is part of the name.
            ScreenLine row;
            Expect(WeChatSearchLogic.FindResultRow(Rows("联系人", "0张三"), box, "张三", out row) == RowMatch.None, "row");
            var title = new ScreenLine { Text = "0张三", X = 0.2678, Y = 0.0641, W = 0.04, H = 0.0196 };
            Expect(!WeChatSearchLogic.TitleMatches(new[] { title }, box, "张三"), "title");
        }

        private static void SectionsSwitch() {
            var box = RealBox();
            ScreenLine row;
            var lines = Rows("搜索网络结果", "文件传输助手", "功能", "文件传输助手", "聊天记录", "文件传输助手");
            Expect(WeChatSearchLogic.FindResultRow(lines, box, "文件传输助手", out row) == RowMatch.Unique && row == lines[3], "right row");
            foreach (string header in new[] { "搜索网络结果", "搜一搜", "网络查找", "聊天记录", "包含：示例", "公众号", "服务号", "小程序", "视频号", "更多" }) {
                Expect(WeChatSearchLogic.FindResultRow(Rows("联系人", "李四", header, "张三"), box, "张三", out row) == RowMatch.None, "below " + header);
                Expect(WeChatSearchLogic.FindResultRow(Rows(header, "张三", "联系人", "李四"), box, "张三", out row) == RowMatch.None, "above " + header);
                Expect(WeChatSearchLogic.FindResultRow(Rows(header, "李四", "联系人", "张三"), box, "张三", out row) == RowMatch.Unique, "after " + header);
            }
            lines = Rows("联系人", "李四", "聊天记录", "张三");
            lines[2].Texts[0] = "厌记录";
            Expect(WeChatSearchLogic.FindResultRow(lines, box, "张三", out row) == RowMatch.None, "half read header left the section open");
            // The same row read twice, the second time placed too low, is one row; the next row is not.
            lines = Rows("联系人", "张三");
            var low = Rows("联系人", "张三")[1];
            low.Y += 0.9 * low.H;
            Expect(WeChatSearchLogic.FindResultRow(WeChatSearchLogic.Merge(lines, new[] { low }), box, "张三", out row) == RowMatch.Unique, "one row counted twice");
            low.Y = lines[1].Y + 0.05;
            Expect(WeChatSearchLogic.FindResultRow(WeChatSearchLogic.Merge(lines, new[] { low }), box, "张三", out row) == RowMatch.Ambiguous, "two rows taken for one");
            // A contact may be called like the start of a header.
            Expect(WeChatSearchLogic.FindResultRow(Rows("群聊", "小程序示例群"), box, "小程序示例群", out row) == RowMatch.Unique, "name like a header");
            lines = Rows("搜索网络结果", "联系人", "张三");
            lines[1].X = 0.1082;
            Expect(WeChatSearchLogic.FindResultRow(lines, box, "张三", out row) == RowMatch.None, "suggestion opened a section");
        }

        private static AppWindowBridge.RECT Rect(int left, int top, int width, int height) {
            return new AppWindowBridge.RECT { Left = left, Top = top, Right = left + width, Bottom = top + height };
        }

        private static void DropdownGeometry() {
            var box = RealBox();
            // A main window left of the primary screen, so signs are covered too.
            var main = Rect(-1500, 40, 1250, 1000);
            var popup = Rect(-1500 + 83, 40 + 94, 552, 795);
            Expect(WeChatDropdown.IsBelowBox(popup, main, box) && WeChatDropdown.IsBelowBox(Rect(-1417, 134, 552, 495), main, box), "real place");
            Expect(!WeChatDropdown.IsBelowBox(Rect(-1417, 134, 140, 795), main, box) && !WeChatDropdown.IsBelowBox(Rect(-1417, 134, 552, 100), main, box), "too small");
            Expect(!WeChatDropdown.IsBelowBox(Rect(-1000, 134, 552, 495), main, box), "beside the box");
            Expect(!WeChatDropdown.IsBelowBox(Rect(-1417, 600, 552, 300), main, box) && !WeChatDropdown.IsBelowBox(Rect(-1600, 0, 1400, 1100), main, box), "far below or covering");
            var line = new ScreenLine { Text = "文件传输助手", X = 0.25, Y = 0.5, W = 0.2, H = 0.02 };
            line.Text = "文件传输助于";
            var mapped = WeChatDropdown.ToMain(line, popup, main);
            Expect(mapped.Texts.SequenceEqual(line.Texts), "readings lost");
            double x = main.Left + mapped.CenterX * 1250, y = main.Top + mapped.CenterY * 1000;
            Expect(Math.Abs(x - (popup.Left + line.CenterX * 552)) < 0.01 && Math.Abs(y - (popup.Top + line.CenterY * 795)) < 0.01, "screen point " + x + "," + y);
            var titles = new[] {
                new ScreenLine { Text = "微信团队", X = 0.2678, Y = 0.0651, W = 0.0514, H = 0.0187 },
                new ScreenLine { Text = "文件传输助手", X = 0.2678, Y = 0.0641, W = 0.0772, H = 0.0196 }
            };
            foreach (var t in titles) Expect(WeChatSearchLogic.TitleMatches(new[] { t }, box, t.Text), "title " + t.Text);
            Expect(!WeChatSearchLogic.TitleMatches(new[] { box, Rows("文件传输助手")[0] }, box, "文件传输助手"), "left column taken for the title");
        }

        /// <summary>The main picture shows only chats; the results exist only in the second picture.</summary>
        private static void OcrReadsDropdown() {
            foreach (double k in new[] { 1.0, 1.25, 1.5, 2.0 }) {
                foreach (bool dark in new[] { false, true }) {
                    string tag = " scale=" + k + (dark ? " dark" : " light");
                    const string name = "文件传输助手";
                    string[] results = { "#搜索网络结果", "文件传输助手怎么用", "#功能", name, "#聊天记录", name };
                    ScreenLine box;
                    using (var image = Draw(k, dark, "李四", "搜索", Names, false, true)) {
                        box = WeChatSearchLogic.FindSearchBox(WeChatLiveSurface.ReadTop(image, k, name));
                        Expect(box != null, "no search box next to the magnifier" + tag);
                        if (box == null) continue;
                    }
                    using (var image = Draw(k, dark, name, name, results, true, true)) {
                        var top = WeChatLiveSurface.ReadTop(image, k, name);
                        Expect(WeChatSearchLogic.SearchBoxShows(top, box, name), "typed name" + tag + " saw " + Seen(top));
                        Expect(WeChatSearchLogic.TitleMatches(top, box, name), "title" + tag + " saw " + Seen(top));
                        var part = new Rectangle((int)(52 * k), (int)(68 * k), (int)(250 * k), (int)(500 * k));
                        var main = Rect(-3000, 25, image.Width, image.Height);
                        var popup = Rect(main.Left + part.X, main.Top + part.Y, part.Width, part.Height);
                        Expect(WeChatDropdown.IsBelowBox(popup, main, box), "place" + tag);
                        using (var picture = image.Clone(part, image.PixelFormat)) {
                            var clock = System.Diagnostics.Stopwatch.StartNew();
                            var lines = WeChatLiveSurface.ReadDropdown(picture, k, box, name, popup, main);
                            Report.AppendLine("  dropdown" + tag + ": " + clock.ElapsedMilliseconds + "ms");
                            ScreenLine row;
                            var state = WeChatSearchLogic.FindResultRow(lines, box, name, out row);
                            // Rows: header 26, row 46, header 26, then the wanted row.
                            Expect(state == RowMatch.Unique && Math.Abs(row.CenterY - (78 + 98 + 17) / 733.0) < 0.02 && Math.Abs(row.X - 110 / 948.0) < 0.01,
                                "row " + state + tag + " saw " + Seen(lines));
                        }
                    }
                }
            }
        }

        private static void OcrSpeakerIsNoTitle() {
            var box = RealBox();
            // 0.076 is the line of the search box, 0.095 the nearest place below the header, 0.12 the old limit.
            foreach (double centre in new[] { 0.095, 0.1, 0.11, 0.12 }) {
                var line = new ScreenLine { Text = "张三", X = 0.3, Y = centre - 0.0084, W = 0.03, H = 0.0168 };
                Expect(!WeChatSearchLogic.TitleMatches(new[] { line }, box, "张三"), "speaker at " + centre);
            }
            var again = RealBox();
            again.Texts[0] = "Q搜索";
            again.Y -= 0.9 * again.H;
            Expect(WeChatSearchLogic.FindSearchBox(new[] { box, again }) == box, "one label read twice");
            again.Y = 0.12;
            Expect(WeChatSearchLogic.FindSearchBox(new[] { box, again }) == null, "two labels taken for one");
            foreach (double k in new[] { 1.0, 1.5 }) {
                foreach (int height in new[] { 733, 1019, 1392 }) {
                    int read = 0;
                    foreach (int y in new[] { 64, 76, 96, 110 }) {
                        string tag = " scale=" + k + " height=" + height + " y=" + y;
                        using (var image = Draw(k, false, "示例研发群(12)", "搜索", new[] { "李四" }, false, true, height, "张三", y)) {
                            var top = WeChatLiveSurface.ReadTop(image, k, "张三");
                            var found = WeChatSearchLogic.FindSearchBox(top);
                            Expect(found != null, "no search box" + tag + " saw " + Seen(top));
                            if (found == null) continue;
                            if (top.Any(l => WeChatSearchLogic.IsName(l, "张三"))) read++;
                            Expect(!WeChatSearchLogic.TitleMatches(top, found, "张三"), "speaker taken for the title" + tag);
                            Expect(WeChatSearchLogic.TitleMatches(WeChatLiveSurface.ReadTop(image, k, "示例研发群"), found, "示例研发群"), "title lost" + tag);
                        }
                    }
                    // Otherwise the check above would prove nothing.
                    Expect(read > 0, "speaker never read, scale=" + k + " height=" + height);
                }
            }
        }

        private static string Seen(IEnumerable<ScreenLine> lines) { return string.Join("|", lines.Select(l => string.Join("/", l.Texts))); }

        private static readonly string[] Names = {
            "张三", "李四", "赵六", "小明", "示例研发群", "丁一", "王小二", "老张", "刘老师", "周同学", "李工", "Demo Group", "示例客户对接群"
        };

        /// <summary>Draws a WeChat-like window: search box, avatars, names, previews, times and a chat title.</summary>
        private static Bitmap Draw(double k, bool dark, string title, string boxText, IEnumerable<string> rows, bool results, bool magnifier = false,
            int height = 733, string speaker = "", int speakerY = 0) {
            var image = new Bitmap((int)(948 * k), (int)(height * k));
            Color side = dark ? Color.FromArgb(38, 38, 38) : Color.FromArgb(237, 237, 237);
            Color pane = dark ? Color.FromArgb(25, 25, 25) : Color.FromArgb(245, 245, 245);
            using (var g = Graphics.FromImage(image))
            using (var ink = new SolidBrush(dark ? Color.FromArgb(215, 215, 215) : Color.FromArgb(25, 25, 25)))
            using (var pale = new SolidBrush(dark ? Color.FromArgb(120, 120, 120) : Color.FromArgb(160, 160, 160)))
            using (var paneBrush = new SolidBrush(pane))
            using (var name = new Font("Microsoft YaHei UI", (float)(14 * k), GraphicsUnit.Pixel))
            using (var small = new Font("Microsoft YaHei UI", (float)(12 * k), GraphicsUnit.Pixel)) {
                g.TextRenderingHint = System.Drawing.Text.TextRenderingHint.AntiAliasGridFit;
                g.Clear(side);
                g.FillRectangle(paneBrush, (float)(310 * k), 0, image.Width, image.Height);
                g.DrawString(boxText, name, boxText == "搜索" ? pale : ink, (float)(87 * k), (float)(42 * k));
                if (magnifier) {
                    using (var pen = new Pen(pale, (float)(1.4 * k))) {
                        g.DrawEllipse(pen, (float)(74 * k), (float)(46 * k), (float)(9 * k), (float)(9 * k));
                        g.DrawLine(pen, (float)(82 * k), (float)(54 * k), (float)(85 * k), (float)(57 * k));
                    }
                }
                g.DrawString(title, name, ink, (float)(330 * k), (float)(36 * k));
                g.DrawString(speaker, small, pale, (float)(374 * k), (float)(speakerY * k));
                double y = 78;
                foreach (string row in rows) {
                    if (row.StartsWith("#", StringComparison.Ordinal)) {
                        g.DrawString(row.Substring(1), small, pale, (float)(66 * k), (float)(y * k));
                        y += 26;
                        continue;
                    }
                    using (var avatar = new SolidBrush(Color.FromArgb(60 + (int)y / 5, 120, 190))) {
                        g.FillRectangle(avatar, (float)(66 * k), (float)(y * k), (float)(34 * k), (float)(34 * k));
                    }
                    g.DrawString(row, name, ink, (float)(110 * k), (float)((results ? y + 8 : y) * k));
                    if (!results) {
                        g.DrawString("好的，明天见", small, pale, (float)(110 * k), (float)((y + 19) * k));
                        g.DrawString("12:30", small, pale, (float)(270 * k), (float)(y * k));
                    }
                    y += 46;
                }
            }
            return image;
        }

        private static void OcrFindsDrawnText() {
            foreach (double k in new[] { 1.0, 1.5, 2.0 }) {
                foreach (bool dark in new[] { false, true }) {
                    string tag = " scale=" + k + (dark ? " dark" : " light");
                    var clock = System.Diagnostics.Stopwatch.StartNew();
                    ScreenLine box;
                    using (var image = Draw(k, dark, "文件传输助手", "搜索", Names, false)) {
                        var topClock = System.Diagnostics.Stopwatch.StartNew();
                        var top = WeChatLiveSurface.ReadTop(image, k, "张三");
                        Report.AppendLine("  top" + tag + ": " + topClock.ElapsedMilliseconds + "ms");
                        box = WeChatSearchLogic.FindSearchBox(top);
                        Expect(box != null, "no search box" + tag + " saw " + string.Join("|", top.Select(l => l.Text)));
                        if (box == null) continue;
                        Expect(Math.Abs(box.CenterX - 0.11) < 0.02 && Math.Abs(box.CenterY - 0.07) < 0.02, "box place" + tag);
                        Expect(!WeChatSearchLogic.TitleMatches(top, box, "张三"), "wrong title accepted" + tag);
                        long before = clock.ElapsedMilliseconds;
                        var missed = new List<string>();
                        int tried = 0;
                        for (int i = 0; i < Names.Length; i++, tried++) {
                            var row = WeChatSearchLogic.FindSessionRow(WeChatLiveSurface.ReadSessions(image, k, box, Names[i]), box, Names[i]);
                            if (row == null) missed.Add(Names[i]);
                            else Expect(Math.Abs(row.CenterY - (78 + 46 * i + 10) / 733.0) < 0.02, "wrong row for " + Names[i] + tag);
                        }
                        Report.AppendLine(string.Format("  list{0}: read {1}/{2}, {3}ms each, not read: {4}", tag, tried - missed.Count,
                            tried, (clock.ElapsedMilliseconds - before) / tried, string.Join(" ", missed)));
                        // Unread names end in an honest "not found"; at 100% the glyphs are smallest.
                        Expect(missed.Count <= (k < 1.5 ? 2 : 1), "too many unread names" + tag);
                    }
                    using (var image = Draw(k, dark, "示例研发群(12)", "示例研发群", new[] { "#群聊", "示例研发群(12)", "示例研发二群(3)", "#聊天记录", "示例研发群" }, true)) {
                        var top = WeChatLiveSurface.ReadTop(image, k, "示例研发群");
                        Expect(WeChatSearchLogic.SearchBoxShows(top, box, "示例研发群"), "typed name" + tag);
                        Expect(WeChatSearchLogic.TitleMatches(top, box, "示例研发群"), "group title" + tag);
                        ScreenLine row;
                        var left = WeChatLiveSurface.ReadResults(image, k, box, "示例研发群");
                        var state = WeChatSearchLogic.FindResultRow(left, box, "示例研发群", out row);
                        Expect(state == RowMatch.Unique && Math.Abs(row.CenterY - 122 / 733.0) < 0.02, "result row " + state + tag + " saw " + string.Join("|", left.Select(l => string.Join("/", l.Texts))));
                    }
                }
            }
        }

        internal static void Note(string text) { Report.AppendLine("  " + text); }

        internal static void Case(string name, Action body) {
            int before = _failed;
            try {
                body();
            } catch (Exception ex) {
                _failed++;
                Report.AppendLine("  threw " + ex.GetType().Name + ": " + ex.Message);
            }
            Report.AppendLine((_failed == before ? "ok   " : "FAIL ") + name);
        }

        internal static void Expect(bool ok, string detail) {
            if (ok) return;
            _failed++;
            Report.AppendLine("  unexpected: " + detail);
        }

        /// <summary>A minimal WeChat: a chat list, a search box, a result list and a title.</summary>
        private sealed class FakeWeChat : IWeChatSurface {
            internal readonly List<string> Sessions = new List<string>();
            internal readonly List<string> Results = new List<string>();
            internal string BoxLabel = "搜索", BoxPrefix = "", Title = "文件传输助手", OpensInstead, Speaker;
            internal bool CursorOk = true, PasteWorks = true, BackupWorks = true, CancelWorks = true, Moving, RowCovered;
            internal string Status = "", Message = "";
            private readonly List<string> _log = new List<string>();
            private string _typed;
            private int _reads;
            internal int MovedClicks, ClickedRow = -1;
            /// <summary>The status every step reports from then on, as SwitchStep.Check does.</summary>
            internal string StopInResults, StopAfterPaste;

            internal string Log { get { return string.Join(",", _log); } }

            internal string Open(string name) {
                try {
                    WeChatContactBridge.OpenChatCore(this, name);
                    Status = "ok";
                } catch (SwitchStopException ex) {
                    Status = ex.Status;
                    Message = ex.Message;
                }
                return Status;
            }

            private static ScreenLine Line(string text, double x, double y) {
                return new ScreenLine { Text = text, X = x, Y = y, W = 0.046, H = 0.017 };
            }

            public List<ScreenLine> ReadTop(string name) {
                var top = new List<ScreenLine> { Line(_typed != null ? BoxPrefix + _typed : BoxLabel, 0.092, 0.068), Line(Title, 0.2678, 0.064) };
                if (Speaker != null) top.Add(Line(Speaker, 0.3, 0.1));
                return top;
            }

            public List<ScreenLine> ReadLeft(ScreenLine box, string name, bool results) {
                if (results && StopInResults != null) throw new SwitchStopException(StopInResults, "");
                double shift = Moving && ++_reads % 2 == 0 ? 0.03 : 0;
                var rows = _typed == null ? Sessions : Results;
                return rows.Select((t, i) => Line(t, WeChatSearchLogic.IsHeaderText(t) ? 0.0843 : 0.1248, 0.13 + shift + i * 0.05)).ToList();
            }

            public int CountDropdowns(ScreenLine box) { return 0; }

            public void Click(ScreenLine target) {
                if (RowCovered && target.Text != BoxLabel) throw new SwitchStopException("covered", "");
                if (target.Text != BoxLabel && MovedClicks-- > 0) throw new SwitchStopException("results_moved", "");
                _log.Add("click:" + target.Text);
                if (target.Text == BoxLabel) return;
                ClickedRow = (int)Math.Round((target.Y - 0.13) / 0.05);
                Title = OpensInstead ?? target.Text;
                _typed = null;
            }

            public void BackupClipboard() {
                if (!BackupWorks) throw new SwitchStopException("clipboard_busy", "");
                _log.Add("backup");
            }

            public void PasteName(string name) {
                _log.Add("paste");
                if (PasteWorks) _typed = name;
            }

            public void RestoreClipboard() { _log.Add("restore"); }

            public bool CursorMayBeInSearchBox() { return CursorOk; }

            public void CloseSearch() {
                if (!CancelWorks) throw new SwitchStopException("focus_lost", "");
                _log.Add("cancel");
            }

            public void Pause(int ms) {
                if (StopAfterPaste != null && _log.Contains("paste")) throw new SwitchStopException(StopAfterPaste, "");
            }
        }
    }
}
