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
            Case("ocr: finds the search box and section rows at the drawn place", OcrFindsDrawnText);
            Report.AppendLine(_failed == 0 ? "PASS" : "FAIL " + _failed);
            if (!string.IsNullOrEmpty(reportPath)) File.WriteAllText(reportPath, Report.ToString(), new UTF8Encoding(false));
            return _failed == 0 ? 0 : 1;
        }

        private static readonly string[] Names = {
            "张三", "李四", "赵六", "小明", "示例研发群", "丁一", "王小二", "老张", "刘老师", "周同学", "李工", "Demo Group", "示例客户对接群"
        };

        /// <summary>Draws a WeChat-like window: search box, avatars, names, previews, times and a chat title.</summary>
        private static Bitmap Draw(double k, bool dark, string title, string boxText, IEnumerable<string> rows, bool results) {
            var image = new Bitmap((int)(948 * k), (int)(733 * k));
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
                g.DrawString(title, name, ink, (float)(330 * k), (float)(36 * k));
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
                        var top = WeChatLiveSurface.ReadTop(image, k, "张三", false);
                        Report.AppendLine("  top" + tag + ": " + topClock.ElapsedMilliseconds + "ms");
                        box = WeChatSearchLogic.FindSearchBox(top) ?? WeChatSearchLogic.FindSearchBox(WeChatLiveSurface.ReadTop(image, k, "张三", true));
                        Expect(box != null, "no search box" + tag + " saw " + string.Join("|", top.Select(l => l.Text)));
                        if (box == null) continue;
                        Expect(Math.Abs(box.CenterX - 0.11) < 0.02 && Math.Abs(box.CenterY - 0.07) < 0.02, "box place" + tag);
                        Expect(!WeChatSearchLogic.TitleMatches(top, box, "张三"), "wrong title accepted" + tag);
                        long before = clock.ElapsedMilliseconds;
                        var missed = new List<string>();
                        int tried = 0;
                        for (int i = 0; i < Names.Length; i++, tried++) {
                            var row = WeChatSearchLogic.FindSessionRow(WeChatLiveSurface.ReadLeft(image, k, box, Names[i], false), box, Names[i]);
                            if (row == null) missed.Add(Names[i]);
                            else Expect(Math.Abs(row.CenterY - (78 + 46 * i + 10) / 733.0) < 0.02, "wrong row for " + Names[i] + tag);
                        }
                        Report.AppendLine(string.Format("  list{0}: read {1}/{2}, {3}ms each, not read: {4}", tag, tried - missed.Count,
                            tried, (clock.ElapsedMilliseconds - before) / tried, string.Join(" ", missed)));
                        // Unread names end in an honest "not found"; at 100% the glyphs are smallest.
                        Expect(missed.Count <= (k < 1.5 ? 2 : 1), "too many unread names" + tag);
                    }
                    using (var image = Draw(k, dark, "示例研发群(12)", "示例研发群", new[] { "#群聊", "示例研发群(12)", "示例研发二群(3)", "#聊天记录", "示例研发群" }, true)) {
                        var top = WeChatLiveSurface.ReadTop(image, k, "示例研发群", false);
                        Expect(WeChatSearchLogic.SearchBoxShows(top, box, "示例研发群"), "typed name" + tag);
                        Expect(WeChatSearchLogic.TitleMatches(top, box, "示例研发群"), "group title" + tag);
                        ScreenLine row;
                        var left = WeChatLiveSurface.ReadLeft(image, k, box, "示例研发群", true);
                        var state = WeChatSearchLogic.FindResultRow(left, box, "示例研发群", out row);
                        Expect(state == RowMatch.Unique && Math.Abs(row.CenterY - 122 / 733.0) < 0.02, "result row " + state + tag + " saw " + string.Join("|", left.Select(l => string.Join("/", l.Texts))));
                    }
                }
            }
        }

        private static void Case(string name, Action body) {
            int before = _failed;
            try {
                body();
            } catch (Exception ex) {
                _failed++;
                Report.AppendLine("  threw " + ex.GetType().Name + ": " + ex.Message);
            }
            Report.AppendLine((_failed == before ? "ok   " : "FAIL ") + name);
        }

        private static void Expect(bool ok, string detail) {
            if (ok) return;
            _failed++;
            Report.AppendLine("  unexpected: " + detail);
        }

        /// <summary>A minimal WeChat: a chat list, a search box, a result list and a title.</summary>
        private sealed class FakeWeChat : IWeChatSurface {
            internal readonly List<string> Sessions = new List<string>();
            internal readonly List<string> Results = new List<string>();
            internal string BoxLabel = "搜索", Title = "文件传输助手", OpensInstead;
            internal bool CursorOk = true, PasteWorks = true, BackupWorks = true, CancelWorks = true, Moving, RowCovered;
            internal string Status = "", Message = "";
            private readonly List<string> _log = new List<string>();
            private string _typed;
            private int _reads;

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

            public List<ScreenLine> ReadTop(string name, bool stretch) {
                return new List<ScreenLine> { Line(_typed ?? BoxLabel, 0.092, 0.068), Line(Title, 0.35, 0.06) };
            }

            public List<ScreenLine> ReadLeft(ScreenLine box, string name, bool results) {
                double shift = Moving && ++_reads % 2 == 0 ? 0.03 : 0;
                var rows = _typed == null ? Sessions : Results;
                return rows.Select((t, i) => Line(t, 0.12, 0.13 + shift + i * 0.05)).ToList();
            }

            public void Click(ScreenLine target) {
                if (RowCovered && target.Text != BoxLabel) throw new SwitchStopException("covered", "");
                _log.Add("click:" + target.Text);
                if (target.Text == BoxLabel) return;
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

            public void Pause(int ms) { }
        }
    }
}
