using System;
using System.Collections.Generic;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    /// <summary>What closing a tab may do; the self-test runs the same steps against a fake.</summary>
    internal interface ITabFrame {
        /// <summary>Reads the strip again. 0 when it cannot be read.</summary>
        int Count();
        /// <summary>Index of the selected tab in the last reading, or -1.</summary>
        int Selected();
        /// <summary>Presses the cross on tab `index` without going there. False when it has none and nothing was pressed.</summary>
        bool PressCross(int index);
        void Select(int index);
        /// <summary>The shortcut for the tab that is selected.</summary>
        void CloseSelected();
        void Pause(int ms);
    }

    /// <summary>
    /// v7.0.1: closes one browser tab, brings the last one back and opens a tab by its number. The last tab is
    /// never closed, because the whole browser would go with it.
    /// </summary>
    internal static class BrowserTabCloser {
        private const int Polls = 6, PollMs = 90, LimitMs = 700;
        internal const string LastTab = "只剩最后一个标签，已防误关整个浏览器";

        /// <summary>`number` 0 is the tab in front. Returns how many are left, or -1 when nobody can tell.</summary>
        internal static int CloseCore(ITabFrame f, int number) {
            int count = f.Count();
            if (count < 1) throw new SwitchStopException("no_strip", "没有看清标签栏，没有关闭");
            if (count == 1) throw new SwitchStopException("last_tab", LastTab);
            if (number > count) throw new SwitchStopException("no_such_tab", "只有 " + count + " 个标签");
            int index = number > 0 ? number - 1 : f.Selected();
            if (index < 0) throw new SwitchStopException("no_strip", "没有看清当前是哪个标签，没有关闭");
            if (!f.PressCross(index)) {
                f.Select(index);
                f.Pause(PollMs);
                // The shortcut closes whatever is selected, so that must be the right one, and not the last.
                if (f.Count() != count || f.Selected() != index) throw new SwitchStopException("tab_unverified", "没有切到那个标签，没有关闭");
                f.CloseSelected();
            }
            for (int i = 0; i < Polls; i++) {
                f.Pause(PollMs);
                if (f.Count() == count - 1) return count - 1;
            }
            return -1;
        }

        internal static NumberLayer Close(IntPtr main, int number, NumberLayer shown, SwitchStep step) {
            var frame = new LiveFrame(main, step);
            if (number > 0 && shown != null && shown.IsTabs && frame.Count() > 0 && !frame.IsStill(shown, number)) {
                step.Finish("tabs_changed", "标签刚动过，编号已更新，请再说一次");
                return Numbers(main);
            }
            int left = CloseCore(frame, number);
            if (left < 0) step.Finish("unverified", "已请求关闭，网页可能在询问，请看一眼浏览器");
            else step.Finish("ok", (number > 0 ? "已关闭第 " + number + " 个标签" : "已关闭当前标签") + "，还剩 " + left + " 个，说「恢复标签」可找回");
            return Numbers(main);
        }

        internal static NumberLayer Restore(IntPtr main, SwitchStep step) {
            var frame = new LiveFrame(main, step);
            int before = frame.Count();
            NativeInput.WaitForFreeHands(step);
            NativeInput.Chord(new[] { NativeInput.Ctrl, NativeInput.Shift, (ushort)'T' }, frame.RequireFront);
            bool more = false;
            for (int i = 0; i < Polls && before > 0 && !more; i++) {
                frame.Pause(PollMs);
                more = frame.Count() > before;
            }
            step.Finish(more ? "ok" : "unverified", more ? "已恢复刚关闭的标签" : "已请求恢复，没有看到新标签");
            return AppWindowBridge.Foreground() == main ? Numbers(main) : null;
        }

        /// <summary>「第三个」 while the tabs carry numbers. Selects it in the strip, so the mouse stays where it is.</summary>
        internal static NumberLayer Open(IntPtr main, int number, NumberLayer shown, SwitchStep step) {
            if (shown.Find(number) == null) throw new SwitchStopException("no_such_tab", "只有 " + shown.Marks.Count + " 个标签");
            var frame = new LiveFrame(main, step);
            if (frame.Count() < 1 || !frame.IsStill(shown, number)) {
                step.Finish("tabs_changed", "标签刚动过，编号已更新，请再说一次");
                return Numbers(main);
            }
            frame.Select(number - 1);
            bool there = false;
            for (int i = 0; i < Polls && !there; i++) {
                frame.Pause(PollMs);
                there = frame.Count() > 0 && frame.Selected() == number - 1;
            }
            step.Finish(there ? "ok" : "unverified", there ? "已切到第 " + number + " 个标签" : "已请求切换标签，未能核对");
            return Numbers(main);
        }

        /// <summary>Null when the strip cannot be read in time.</summary>
        internal static NumberLayer Numbers(IntPtr main) {
            var strip = BrowserTabBridge.ReadStrip(main, false);
            var layer = strip == null || strip.Count == 0 ? null : TabFinder.Number(main, strip.Tabs);
            if (layer != null) layer.IsTabs = true;
            return layer;
        }

        private sealed class LiveFrame : ITabFrame {
            private readonly IntPtr _main;
            private readonly SwitchStep _step;
            private List<UiNode> _tabs = new List<UiNode>();

            internal LiveFrame(IntPtr main, SwitchStep step) {
                _main = main;
                _step = step;
            }

            /// <summary>The browser window itself, not a dialog of it, which would get the keys instead.</summary>
            internal void RequireFront() {
                _step.Check();
                if (AppWindowBridge.Foreground() != _main || Array.IndexOf(BrowserNavBridge.Browsers, AppWindowBridge.ProcessOf(_main)) < 0) {
                    throw new SwitchStopException("focus_lost", "浏览器不在最前，已停止");
                }
            }

            public int Count() {
                _step.Check();
                var strip = BrowserTabBridge.ReadStrip(_main, false);
                _tabs = strip == null ? new List<UiNode>() : strip.Tabs;
                return _tabs.Count;
            }

            public int Selected() {
                var tabs = _tabs;
                string found = WeChatLiveSurface.RunLimited(() => {
                    int index = -1;
                    for (int i = 0; i < tabs.Count; i++) {
                        if (!tabs[i].Selected()) continue;
                        if (index >= 0) return "-1";
                        index = i;
                    }
                    return index.ToString();
                }, LimitMs);
                return found == null ? -1 : int.Parse(found);
            }

            /// <summary>The number still stands on the very same tab and no tab came or went.</summary>
            internal bool IsStill(NumberLayer shown, int number) {
                var mark = shown.Find(number);
                var tabs = _tabs;
                return mark != null && shown.Marks.Count == tabs.FindAll(t => !t.Place.IsEmpty).Count && number <= tabs.Count
                    && WeChatLiveSurface.RunLimited(() => Automation.Compare(mark.Element, tabs[number - 1].Element) ? "same" : "other", LimitMs) == "same";
            }

            public bool PressCross(int index) {
                RequireFront();
                var tab = _tabs[index];
                // No answer in time does not mean that nothing was pressed; then only the count tells.
                return WeChatLiveSurface.RunLimited(() => {
                    var cross = TabFinder.CloseButton(tab);
                    object pattern;
                    if (cross == null || !cross.Element.TryGetCurrentPattern(InvokePattern.Pattern, out pattern)) return "none";
                    ((InvokePattern)pattern).Invoke();
                    return "pressed";
                }, LimitMs) != "none";
            }

            public void Select(int index) {
                RequireFront();
                BrowserTabBridge.RunSelect(_tabs[index].Element);
            }

            public void CloseSelected() {
                NativeInput.WaitForFreeHands(_step);
                NativeInput.Chord(new[] { NativeInput.Ctrl, (ushort)'W' }, RequireFront);
            }

            public void Pause(int ms) { _step.WaitUntil(() => false, ms); }
        }
    }
}
