using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Reflection;
using System.Web.Script.Serialization;
using System.Windows.Automation;
using System.Windows.Controls;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0.1 cases of `--selftest-v70`: tabs, documents, automatic numbers and the cards that take more words.
    /// The trees are built by hand after the ones measured at 150%. Nothing is read from real windows.
    /// </summary>
    internal static class NumbersSelfTest {
        internal static void AddCases() {
            WeChatSelfTest.Case("tabs: the native container only, by place, whatever the page or the frame looks like", NativeTabs);
            WeChatSelfTest.Case("tabs: without a named container the top of the frame counts", FallbackTabs);
            WeChatSelfTest.Case("tabs: a document is never entered", DocumentsStayClosed);
            WeChatSelfTest.Case("tabs: the last one is never closed, whatever is asked", LastTabStays);
            WeChatSelfTest.Case("tabs: closed by the cross, or selected, checked and closed by shortcut", ClosingFlow);
            WeChatSelfTest.Case("documents: WPS tabs by place, the active one is last in the tree", WpsDocuments);
            WeChatSelfTest.Case("documents: shortcuts, and Page Up/Down carry the extended flag", OfficeKeys);
            WeChatSelfTest.Case("numbers: which bar shows its own, and which state shows none", StandingNumbers);
            WeChatSelfTest.Case("numbers: a number that has just appeared was not the one that was meant", TooNew);
            WeChatSelfTest.Case("cards: 「继续说」 stands on all three and the kept text is shown", ContinueButtons);
            WeChatSelfTest.Case("settings: recordings are off, the languages are both, and both are sent", RecordingSwitch);
        }

        private static void Expect(bool ok, string detail) { WeChatSelfTest.Expect(ok, detail); }

        private const int Left = 200, Top = 100;

        /// <summary>`x` and `y` are relative to the window, as they were measured.</summary>
        private static UiNode Node(ControlType type, string cls, string name, int x, int y, int w, int h, params UiNode[] children) {
            return new UiNode { Type = type, Class = cls, Name = name, Place = new Rectangle(Left + x, Top + y, w, h), Load = () => children };
        }

        private static UiNode Tab(string name, int x, string cls = "Tab") {
            return Node(ControlType.TabItem, cls, name, x, 11, 240, 62, Node(ControlType.Button, "TabCloseButton", "关闭", x + 200, 30, 24, 24));
        }

        private static string Names(IEnumerable<UiNode> tabs) { return string.Join(",", tabs.Select(t => t.Name)); }

        /// <summary>What a page full of tabs looks like, with the very class names of the frame.</summary>
        private static UiNode Page(int y) {
            return Node(ControlType.Document, "Chrome_RenderWidgetHostHWND", "page", 0, y, 1500, 800,
                Node(ControlType.Tab, "TabContainer", "nav", 0, y, 900, 40, Tab("page-1", 0), Tab("page-2", 240)),
                Node(ControlType.TabItem, "Tab", "page-3", 0, y, 90, 40));
        }

        private static UiNode Frame(params UiNode[] tabs) {
            var container = Node(ControlType.Tab, "TabContainer", "", 0, 11, 1300, 62, tabs);
            var strip = Node(ControlType.Pane, "TabStripRegionView", "", 0, 11, 1400, 62, container, Node(ControlType.Button, "", "新标签页", 1310, 20, 40, 40));
            // A second row of the frame with things that call themselves tabs: the toolbar and the bookmarks.
            var toolbar = Node(ControlType.ToolBar, "ToolbarView", "", 0, 73, 1500, 60, Node(ControlType.TabItem, "ToolbarButton", "toolbar", 10, 80, 50, 40));
            return Node(ControlType.Window, "Chrome_WidgetWin_1", "", 0, 0, 1500, 1000, Page(193), Node(ControlType.Pane, "BrowserRootView", "", 0, 0, 1500, 1000, strip, toolbar, Page(133)));
        }

        private static void NativeTabs() {
            // In the tree the order is that of creation, on the screen it is not.
            var root = Frame(Tab("c", 480), Tab("a", 0), Tab("d", 720), Tab("b", 240));
            string found = Names(TabFinder.BrowserTabs(root, 1.5));
            Expect(found == "a,b,c,d", found);
            var many = Enumerable.Range(0, 40).Select(i => Tab("t" + i.ToString("00"), 1200 - i * 30)).ToArray();
            var all = TabFinder.BrowserTabs(Frame(many), 1.5);
            Expect(all.Count == 40 && all[0].Name == "t39" && all[39].Name == "t00", "of forty: " + all.Count);
            foreach (var tab in all) Expect(tab.Place.Y - Top >= 11 && tab.Place.Bottom - Top <= 73, "outside the strip");
            // The new tab button and groups are no tabs.
            var group = Node(ControlType.Button, "TabGroupHeader", "group", 100, 11, 60, 62);
            found = Names(TabFinder.BrowserTabs(Frame(Tab("a", 0), group, Tab("b", 240)), 1.5));
            Expect(found == "a,b", found);
        }

        private static void FallbackTabs() {
            var strip = Node(ControlType.Pane, "EdgeTabStrip", "", 0, 0, 1400, 70, Tab("b", 240, "EdgeTab"), Tab("a", 0, "EdgeTab"));
            var below = Node(ControlType.TabItem, "x", "far down", 0, 400, 80, 30);
            var root = Node(ControlType.Window, "Chrome_WidgetWin_1", "", 0, 0, 1500, 1000, Page(60), strip, below);
            string found = Names(TabFinder.BrowserTabs(root, 1.5));
            Expect(found == "a,b", found);
            Expect(TabFinder.BrowserTabs(Node(ControlType.Window, "x", "", 0, 0, 1500, 1000, Page(0)), 1.5).Count == 0, "a page alone has no tabs");
        }

        private static void DocumentsStayClosed() {
            int opened = 0;
            var page = Page(193);
            var inside = page.Load;
            page.Load = () => { opened++; return inside(); };
            var root = Node(ControlType.Window, "x", "", 0, 0, 1500, 1000, page, Node(ControlType.Pane, "", "", 0, 0, 1500, 70, Tab("a", 0)));
            Expect(TabFinder.Below(root).Count() == 3, "nodes " + TabFinder.Below(root).Count());
            TabFinder.BrowserTabs(root, 1.5);
            TabFinder.DocumentTabs(root);
            Expect(opened == 0, "the page was looked into " + opened + " times");
        }

        private sealed class FakeTabs : ITabFrame {
            internal List<string> Tabs = new List<string>();
            internal int At;
            internal bool HasCross = true, SelectWorks = true, Asks, Unreadable;
            internal readonly List<string> Log = new List<string>();

            public int Count() { return Unreadable ? 0 : Tabs.Count; }
            public int Selected() { return At; }
            public bool PressCross(int index) {
                if (!HasCross) return false;
                Log.Add("cross:" + Tabs[index]);
                if (!Asks) Tabs.RemoveAt(index);
                return true;
            }
            public void Select(int index) {
                Log.Add("select:" + Tabs[index]);
                if (SelectWorks) At = index;
            }
            public void CloseSelected() {
                Log.Add("shortcut:" + Tabs[At]);
                if (!Asks) Tabs.RemoveAt(At);
            }
            public void Pause(int ms) { }

            internal string Close(int number) {
                try {
                    return BrowserTabCloser.CloseCore(this, number).ToString();
                } catch (SwitchStopException stop) {
                    return stop.Status == "last_tab" ? stop.Message : stop.Status;
                }
            }
        }

        private static FakeTabs Open(params string[] tabs) { return new FakeTabs { Tabs = tabs.ToList() }; }

        private static void LastTabStays() {
            foreach (int number in new[] { 0, 1, 2, 9 }) {
                foreach (bool cross in new[] { true, false }) {
                    var f = Open("only");
                    f.HasCross = cross;
                    string said = f.Close(number);
                    Expect(said == "只剩最后一个标签，已防误关整个浏览器" && f.Log.Count == 0 && f.Tabs.Count == 1, number + ": " + said + " " + string.Join(",", f.Log));
                }
            }
            // One after the other down to the last.
            var three = Open("a", "b", "c");
            Expect(three.Close(1) == "2" && three.Close(0) == "1" && three.Close(0) == BrowserTabCloser.LastTab && three.Tabs.Count == 1, "down to one");
            var blind = Open("a", "b");
            blind.Unreadable = true;
            Expect(blind.Close(0) == "no_strip" && blind.Log.Count == 0, "closed without knowing how many there are");
        }

        private static void ClosingFlow() {
            var f = Open("a", "b", "c");
            Expect(f.Close(2) == "2" && string.Join(",", f.Log) == "cross:b" && string.Join(",", f.Tabs) == "a,c", string.Join(",", f.Log));
            f = Open("a", "b", "c");
            f.At = 2;
            Expect(f.Close(0) == "2" && string.Join(",", f.Tabs) == "a,b", "the tab in front");
            f = Open("a", "b", "c");
            f.HasCross = false;
            Expect(f.Close(3) == "2" && string.Join(",", f.Log) == "select:c,shortcut:c", string.Join(",", f.Log));
            f = Open("a", "b", "c");
            f.HasCross = f.SelectWorks = false;
            Expect(f.Close(3) == "tab_unverified" && string.Join(",", f.Log) == "select:c" && f.Tabs.Count == 3, "closed the wrong tab: " + string.Join(",", f.Log));
            f = Open("a", "b");
            Expect(f.Close(5) == "no_such_tab" && f.Log.Count == 0, "a number that is not there");
            f = Open("a", "b");
            f.Asks = true;
            Expect(f.Close(1) == "-1" && f.Log.Count == 1, "asked once, not again: " + string.Join(",", f.Log));
            f = Open("a", "b");
            f.At = -1;
            Expect(f.Close(0) == "no_strip" && f.Log.Count == 0, "which tab is in front?");
            var tab = Tab("a", 0);
            Expect(TabFinder.CloseButton(tab).Class == "TabCloseButton", "cross by class");
            var named = Node(ControlType.TabItem, "Tab", "a", 0, 11, 240, 62, Node(ControlType.Button, "x", "静音", 150, 30, 24, 24), Node(ControlType.Button, "x", "Close", 200, 30, 24, 24));
            Expect(TabFinder.CloseButton(named).Name == "Close", "cross by name");
            Expect(TabFinder.CloseButton(Node(ControlType.TabItem, "Tab", "关闭说明", 0, 11, 40, 62)) == null, "the tab itself is no cross");
        }

        private static UiNode Doc(string name, int x) { return Node(ControlType.Group, "KPromeTab", name, x, 8, 300, 54); }

        private static void WpsDocuments() {
            // Qt raises the active document, so it comes last although it is the first one on the screen.
            var area = Node(ControlType.Group, "QScrollArea", "", 330, 0, 1200, 62,
                Node(ControlType.Group, "QWidget", "qt_scrollarea_viewport", 330, 0, 1200, 62,
                    Node(ControlType.Group, "QWidget", "", 330, 0, 1200, 62, Doc("b", 630), Doc("c", 930), Doc("a", 330)), Node(ControlType.Group, "KPromeCompanyTab", "company", 1230, 8, 90, 54)));
            var bar = Node(ControlType.Group, "KPromeTabBar2024", "", 0, 0, 1700, 62, Node(ControlType.Group, "KPromeTab", "home", 0, 8, 300, 54), area,
                Node(ControlType.Group, "KPromeCompanyTabButton", "company", 1560, 8, 90, 54));
            var root = Node(ControlType.Window, "KPromeMainWindow", "", 0, 0, 1700, 1000, Node(ControlType.Document, "", "text", 0, 200, 1700, 800, Doc("in-text", 0)),
                Node(ControlType.Group, "KPromeHeader", "", 0, 0, 1700, 62, bar));
            string found = Names(TabFinder.DocumentTabs(root));
            Expect(found == "a,b,c", found);
            // Scrolled out of the bar: it could not be clicked there.
            area.Load = () => new[] { Doc("hidden", 1600), Doc("b", 700), Doc("a", 400), Doc("before", 20) };
            found = Names(TabFinder.DocumentTabs(root));
            Expect(found == "a,b", found);
            Expect(TabFinder.DocumentTabs(Node(ControlType.Window, "x", "", 0, 0, 1700, 1000, Doc("loose", 0))).Count == 0, "no bar, no documents");
        }

        private static void OfficeKeys() {
            Func<string, string, string> keys = (tool, to) => string.Join("+", (OfficeBridge.KeysFor(tool, to) ?? new ushort[0]).Select(k => k.ToString("X")));
            Expect(keys("switch_sheet", "next") == "A2+22" && keys("switch_sheet", "prev") == "A2+21", "sheets: Ctrl with Page Down and Page Up");
            Expect(keys("switch_document", "next") == "A2+9" && keys("switch_document", "prev") == "A2+A0+9", "documents: Ctrl Tab and Ctrl Shift Tab");
            Expect(keys("switch_sheet", "last") == "" && keys("close_document", "next") == "", "nothing else");
            Expect(NativeInput.FlagsFor(0x22, false) == 1 && NativeInput.FlagsFor(0x22, true) == 3 && NativeInput.FlagsFor(0x21, false) == 1, "extended");
            Expect(NativeInput.FlagsFor(NativeInput.Ctrl, false) == 0 && NativeInput.FlagsFor(NativeInput.Tab, true) == 2 && NativeInput.FlagsFor((ushort)'W', false) == 0, "ordinary keys");
        }

        private static void StandingNumbers() {
            Expect(BubbleWindow.HasNumbers("reading_browser", "chrome") && BubbleWindow.HasNumbers("reading_browser", "msedge") && BubbleWindow.HasNumbers("reading_wechat", "weixin"), "browser and WeChat");
            Expect(BubbleWindow.HasNumbers("reading_screen", "wps") && BubbleWindow.HasNumbers("reading_screen", "et"), "WPS");
            Expect(!BubbleWindow.HasNumbers("reading_screen", "notepad") && !BubbleWindow.HasNumbers("reading_browser", "weixin") && !BubbleWindow.HasNumbers("reading_wechat", "chrome")
                && !BubbleWindow.HasNumbers("reading_screen", "chrome") && !BubbleWindow.HasNumbers("reading_browser", ""), "another program in front");
            foreach (string state in new[] { "standby", "listening", "listening_needs_you_custom", "preview_wechat_draft", "preview_confirm", "confirming_needs_you_reply", "command_palette",
                "reading_orca_chat", "choosing_bot_to_open", "reviewing_needs_you", "toast", "enrolling" }) {
                Expect(!BubbleWindow.KeepsNumbers(state) && !BubbleWindow.WantsNumbers(new StateDto { State = state }), "numbers during " + state);
            }
            foreach (string state in new[] { "reading_wechat", "reading_browser", "reading_screen" }) Expect(BubbleWindow.WantsNumbers(new StateDto { State = state }), state);
            Expect(!BubbleWindow.WantsNumbers(new StateDto { State = "reading_browser", Choices = { "a" } }), "a list on the card has the numbers");
            // The layer follows what is there.
            Func<int[], NumberLayer> layer = xs => new NumberLayer { IsTabs = true, Marks = xs.Select((x, i) => new NumberMark { Number = i + 1, Place = new Rectangle(x, 11, 100, 60) }).ToList() };
            Expect(BubbleWindow.SameNumbers(layer(new[] { 0, 100 }), layer(new[] { 1, 101 })), "nothing happened");
            Expect(!BubbleWindow.SameNumbers(layer(new[] { 0, 100 }), layer(new[] { 0 })) && !BubbleWindow.SameNumbers(layer(new[] { 0, 100 }), layer(new[] { 0, 130 })) && !BubbleWindow.SameNumbers(null, layer(new[] { 0 })), "a tab came, went or moved");
            Expect(new NumberLayer { IsTabs = true }.IsStanding && new NumberLayer { IsDocuments = true }.IsStanding && new NumberLayer { IsWeChatList = true }.IsStanding
                && !new NumberLayer { IsPage = true }.IsStanding && !new NumberLayer().IsStanding, "what is asked for does not stand");
        }

        private static void TooNew() {
            var layer = new NumberLayer { ShownAt = 5000 };
            Expect(layer.IsTooNew(5300) && !layer.IsTooNew(6100) && !new NumberLayer().IsTooNew(10), "one second");
            Expect(new NumberLayer { ShownAt = int.MaxValue - 100 }.IsTooNew(int.MinValue + 100) && !new NumberLayer { ShownAt = int.MaxValue - 100 }.IsTooNew(int.MinValue + 2000), "the clock starts over");
            foreach (var step in new[] { new PlanStepDto { Tool = "click_number", Value = "2" }, new PlanStepDto { Tool = "close_tab", Value = "2" }, new PlanStepDto { Tool = "wechat_open_visible_row", Value = "2" } }) {
                var now = new NumberLayer { ShownAt = Environment.TickCount == 0 ? 1 : Environment.TickCount };
                Expect(Refuses(step, now), step.Tool + " on numbers that were just drawn");
                Expect(!Refuses(step, new NumberLayer { ShownAt = unchecked(Environment.TickCount - 5000) }) && !Refuses(step, null), step.Tool);
            }
            Expect(!Refuses(new PlanStepDto { Tool = "close_tab" }, new NumberLayer { ShownAt = Environment.TickCount }), "the tab in front has no number");
        }

        private static bool Refuses(PlanStepDto step, NumberLayer shown) {
            try {
                DesktopPlanRunner.RequireSeen(step, shown, shown);
                return false;
            } catch (SwitchStopException stop) {
                return stop.Status == "numbers_changed";
            }
        }

        private const BindingFlags Hidden = BindingFlags.NonPublic | BindingFlags.Instance;

        private static T Field<T>(object owner, string name) { return (T)owner.GetType().GetField(name, Hidden).GetValue(owner); }

        private static IEnumerable<string> Buttons(System.Windows.DependencyObject from) {
            foreach (object child in System.Windows.LogicalTreeHelper.GetChildren(from)) {
                var button = child as Button;
                if (button != null) yield return button.Content as string ?? "";
                var deeper = child as System.Windows.DependencyObject;
                if (deeper != null) foreach (string text in Buttons(deeper)) yield return text;
            }
        }

        private static void ContinueButtons() {
            var bubble = new BubbleWindow(null, null);
            foreach (string panel in new[] { "_draftPanel", "_previewCardBorder", "_nyConfirmPanel" }) {
                var texts = Buttons(Field<System.Windows.DependencyObject>(bubble, panel)).ToList();
                Expect(texts.Count(t => t == "继续说") == 1 && texts.Contains("确认发送"), panel + ": " + string.Join("/", texts));
            }
            bubble.ApplyState(new StateDto { State = "listening", Epoch = 1, DictationFor = "wechat", WechatRecipient = "示例研发群", TextBefore = "今天下午三点开会" });
            Expect(Field<TextBlock>(bubble, "_listenBefore").Text == "已保留原文：今天下午三点开会" && Field<Border>(bubble, "_listenBeforeBox").Visibility == System.Windows.Visibility.Visible, "the kept text");
            Expect(Field<TextBox>(bubble, "_dictationTextBox").Text == "", "the kept text must not be dictated twice");
            bubble.ApplyState(new StateDto { State = "listening", Epoch = 2 });
            Expect(Field<Border>(bubble, "_listenBeforeBox").Visibility == System.Windows.Visibility.Collapsed, "nothing was kept");
            bubble.Close();
        }

        private static void RecordingSwitch() {
            var settings = new SettingsWindow(null) { AllowRealClose = true };
            var box = Field<CheckBox>(settings, "_evalSwitch");
            Func<AsrSettings> current = () => (AsrSettings)settings.GetType().GetMethod("CurrentAsr", Hidden).Invoke(settings, null);
            Expect(((TextBlock)box.Content).Text == "本机真声评测录音（仅存本机，24 小时自动清理，绝不上传）", "the words of the switch");
            Expect(Buttons(settings).Contains("一键清空评测录音"), "the button that clears");
            Expect(box.IsChecked == false && !current().EvalRecording && current().LanguageMode == "zh_yue", "a new installation");
            settings.ApplySettingsSnapshot(new SettingsSnapshotDto { EvalRecording = true, EvalRecordingCount = 7, AsrLanguageMode = "zh" });
            Expect(current().EvalRecording && current().LanguageMode == "zh" && Field<TextBlock>(settings, "_evalStatus").Text == "本机现有 7 段", "what the core says");
            settings.ApplySettingsSnapshot(new SettingsSnapshotDto());
            Expect(!current().EvalRecording, "a core that says nothing about recordings");
            settings.Close();
            var sent = new Dictionary<string, object>();
            typeof(CoreIpcClient).GetMethod("AddAsrSettings", BindingFlags.NonPublic | BindingFlags.Static).Invoke(null, new object[] { sent, new AsrSettings { EvalRecording = true, LanguageMode = "zh" } });
            string json = new JavaScriptSerializer().Serialize(sent);
            Expect(json.Contains("\"eval_recording\":true") && json.Contains("\"asr_language_mode\":\"zh\""), json);
        }
    }
}
