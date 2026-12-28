using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Runtime.InteropServices;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    /// <summary>What a strip reading says about a finished tab request.</summary>
    internal enum TabVerdict { Done, OnlySoMany, Elsewhere, Unknown }

    /// <summary>
    /// v6.3.1: switches browser tabs with the browser's own shortcuts and reads the tab strip back; scrolls
    /// the page with the wheel, so neither the address bar nor a form is ever touched.
    /// </summary>
    internal static class BrowserTabBridge {
        [DllImport("user32.dll")] private static extern bool GetWindowRect(IntPtr hWnd, out AppWindowBridge.RECT r);

        private const int HardTimeoutMs = 5000, StripLimitMs = 700, CheckPolls = 4, PollMs = 80;
        /// <summary>Tabs of the browser start above this line; a page may contain role="tab" elements below it.</summary>
        private const double StripHeight = 120;
        private const int MaxDepth = 16;

        internal sealed class Strip {
            internal List<AutomationElement> Tabs = new List<AutomationElement>();
            internal int Selected = -1;
            internal int Count { get { return Tabs.Count; } }
        }

        internal static OrcaBridgeResult Run(SwitchAppDto dto, Func<bool> cancelled) {
            return AppWindowBridge.RunSerialized("app_control", HardTimeoutMs, cancelled, step => {
                IntPtr main = dto.Raise ? AppWindowBridge.ActivateTarget(dto, step) : AppWindowBridge.RequireFront(dto, step);
                if (Array.IndexOf(WeChatChatActions.Directions, dto.Action) >= 0) Scroll(main, dto.Action, step);
                else SwitchTab(main, dto.Action, step);
            });
        }

        /// <summary>Null for anything that is not a tab action.</summary>
        internal static ushort[] KeysFor(string action) {
            switch (action) {
                case "next": return new[] { NativeInput.Ctrl, NativeInput.Tab };
                case "prev": return new[] { NativeInput.Ctrl, NativeInput.Shift, NativeInput.Tab };
                case "last": return new[] { NativeInput.Ctrl, (ushort)'9' };
            }
            return action.Length == 1 && action[0] >= '1' && action[0] <= '8' ? new[] { NativeInput.Ctrl, (ushort)action[0] } : null;
        }

        internal static void SwitchTab(IntPtr main, string action, SwitchStep step) {
            ushort[] keys = KeysFor(action);
            if (keys == null) throw new SwitchStopException("failed", "不支持的标签操作");
            var before = ReadStrip(main);
            NativeInput.WaitForFreeHands(step);
            NativeInput.Chord(keys, () => RequireFront(main, step));

            var after = before == null ? null : ReadStrip(main);
            int from = before == null ? -1 : before.Selected;
            for (int i = 0; i < CheckPolls && after != null && Judge(action, from, after.Selected, after.Count) == TabVerdict.Elsewhere; i++) {
                step.WaitUntil(() => false, PollMs);
                after = ReadStrip(main);
            }
            var verdict = after == null ? TabVerdict.Unknown : Judge(action, from, after.Selected, after.Count);
            if (verdict == TabVerdict.Elsewhere) {
                // The shortcut did nothing: pick the same tab in the strip, once.
                int wanted = Wanted(action, from, after.Count);
                RequireFront(main, step);
                RunSelect(after.Tabs[wanted]);
                step.WaitUntil(() => false, PollMs);
                after = ReadStrip(main);
                if (after != null && after.Selected != wanted) {
                    throw new SwitchStopException("tab_unverified", "未能切换标签，请重试");
                }
                verdict = after == null ? TabVerdict.Unknown : TabVerdict.Done;
            }
            UiLogger.Info("BrowserTab", "action=" + action + " verdict=" + verdict + " tabs=" + (after == null ? -1 : after.Count));
            if (verdict == TabVerdict.OnlySoMany) step.Finish("no_such_tab", after.Count == 1 ? "只有一个标签" : "只有 " + after.Count + " 个标签");
            else if (verdict == TabVerdict.Unknown) step.Finish("unverified", "已发出标签切换，未能核对");
            else step.Finish("ok", Describe(action, after));
        }

        private static string Describe(string action, Strip strip) {
            string place = "（第 " + (strip.Selected + 1) + " 个，共 " + strip.Count + " 个）";
            if (action == "next") return "已切到下一个标签" + place;
            if (action == "prev") return "已切到上一个标签" + place;
            return action == "last" ? "已切到最后一个标签" : "已切到第 " + action + " 个标签";
        }

        /// <summary>Index the request leads to, or -1 when the start is unknown or there is no such tab.</summary>
        internal static int Wanted(string action, int from, int count) {
            if (action == "last") return count - 1;
            if (action == "next" || action == "prev") {
                return from < 0 || from >= count ? -1 : (from + (action == "next" ? 1 : count - 1)) % count;
            }
            int index = action[0] - '1';
            return index < count ? index : -1;
        }

        internal static TabVerdict Judge(string action, int from, int selected, int count) {
            if (count == 0 || selected < 0) return TabVerdict.Unknown;
            bool step = action == "next" || action == "prev";
            if (step && count == 1) return TabVerdict.OnlySoMany;
            int wanted = Wanted(action, from, count);
            if (wanted < 0) return step ? TabVerdict.Unknown : TabVerdict.OnlySoMany;
            return selected == wanted ? TabVerdict.Done : TabVerdict.Elsewhere;
        }

        private static void RequireFront(IntPtr main, SwitchStep step) {
            step.Check();
            if (!AppWindowBridge.IsInFront(main)) throw new SwitchStopException("focus_lost", "浏览器窗口失去焦点，已停止");
        }

        private static void RunSelect(AutomationElement tab) {
            WeChatLiveSurface.RunLimited(() => {
                ((SelectionItemPattern)tab.GetCurrentPattern(SelectionItemPattern.Pattern)).Select();
                return "";
            }, StripLimitMs);
        }

        /// <summary>Null when the browser does not answer in time or does not show exactly one selected tab.</summary>
        internal static Strip ReadStrip(IntPtr main) {
            AppWindowBridge.RECT rect;
            if (!GetWindowRect(main, out rect)) return null;
            return WeChatLiveSurface.RunLimited(() => {
                var request = new CacheRequest();
                request.Add(AutomationElement.ControlTypeProperty);
                request.Add(AutomationElement.BoundingRectangleProperty);
                var walker = TreeWalker.ControlViewWalker;
                var strip = new Strip();
                strip.Tabs = Collect(AutomationElement.FromHandle(main), e => Children(walker, e, request), KindOf, TopOf, rect.Top).ToList();
                var selected = strip.Tabs.Select((t, i) => IsSelected(t) ? i : -1).Where(i => i >= 0).ToList();
                if (selected.Count != 1) return null;
                strip.Selected = selected[0];
                return strip;
            }, StripLimitMs);
        }

        internal enum NodeKind { Tab, Page, Other }

        /// <summary>
        /// Tab items of the browser frame in tree order. Never looks inside a web page, and drops everything
        /// that starts 120px or more below the window top.
        /// </summary>
        internal static IEnumerable<T> Collect<T>(T node, Func<T, IEnumerable<T>> children, Func<T, NodeKind> kind, Func<T, double?> top, double windowTop, int depth = 0) {
            if (depth > MaxDepth) yield break;
            foreach (T child in children(node)) {
                double? y = top(child);
                NodeKind k = kind(child);
                if (k == NodeKind.Page || y.HasValue && y.Value >= windowTop + StripHeight) continue;
                if (k == NodeKind.Tab) {
                    if (y.HasValue) yield return child;
                    continue;
                }
                foreach (T found in Collect(child, children, kind, top, windowTop, depth + 1)) yield return found;
            }
        }

        private static IEnumerable<AutomationElement> Children(TreeWalker walker, AutomationElement parent, CacheRequest request) {
            for (var e = walker.GetFirstChild(parent, request); e != null; e = walker.GetNextSibling(e, request)) yield return e;
        }

        private static NodeKind KindOf(AutomationElement e) {
            var type = e.Cached.ControlType;
            return type == ControlType.TabItem ? NodeKind.Tab : type == ControlType.Document ? NodeKind.Page : NodeKind.Other;
        }

        private static double? TopOf(AutomationElement e) {
            var r = e.Cached.BoundingRectangle;
            return r.IsEmpty ? (double?)null : r.Top;
        }

        private static bool IsSelected(AutomationElement tab) {
            object pattern;
            return tab.TryGetCurrentPattern(SelectionItemPattern.Pattern, out pattern) && ((SelectionItemPattern)pattern).Current.IsSelected;
        }

        /// <summary>One notch moves a page 100 logical pixels.</summary>
        internal static int PageNotches(int windowHeight, double scale) {
            return Math.Max(3, Math.Min(12, (int)Math.Round((windowHeight / scale - 130) * 0.85 / 100)));
        }

        private static void Scroll(IntPtr main, string direction, SwitchStep step) {
            AppWindowBridge.RECT r;
            if (!GetWindowRect(main, out r)) throw new SwitchStopException("capture_failed", "无法读取浏览器窗口位置，已停止");
            int width = r.Right - r.Left, height = r.Bottom - r.Top;
            bool moved = new WheelScroll {
                Window = main, Rect = r, Step = step,
                At = new Point(width / 2, height / 2),
                Watched = new Rectangle(width / 10, height / 5, width * 8 / 10, height * 7 / 10),
                PageNotches = PageNotches(height, AppWindowBridge.DpiScale(main)),
                EdgeNotches = 250, EdgeBursts = 6, UntilStill = true,
                Capture = () => WeChatVision.Capture(main, width, height)
            }.Run(direction);
            step.Finish(moved ? "ok" : "at_boundary", WeChatChatActions.ScrollReceipt(direction, moved, "，或此页不能滚动"));
        }
    }
}
