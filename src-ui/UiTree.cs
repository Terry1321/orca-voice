using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0.1: one element of another program's window, read through UI Automation. Its children are only
    /// asked for when somebody looks at them. The self-tests build the same trees by hand.
    /// </summary>
    internal sealed class UiNode {
        internal string Class = "";
        /// <summary>Looked at, never logged.</summary>
        internal string Name = "";
        internal ControlType Type = ControlType.Pane;
        /// <summary>In screen pixels; this process is per-monitor DPI aware. Empty when it is not on the screen.</summary>
        internal Rectangle Place;
        internal AutomationElement Element;
        internal Func<IEnumerable<UiNode>> Load = () => new UiNode[0];
        internal Func<bool> Selected = () => false;

        internal Point Middle { get { return new Point(Place.X + Place.Width / 2, Place.Y + Place.Height / 2); } }

        internal static UiNode Of(IntPtr window) {
            var request = new CacheRequest();
            foreach (var p in new[] { AutomationElement.ControlTypeProperty, AutomationElement.ClassNameProperty, AutomationElement.NameProperty,
                AutomationElement.BoundingRectangleProperty }) request.Add(p);
            return From(AutomationElement.FromHandle(window).GetUpdatedCache(request), request);
        }

        private static UiNode From(AutomationElement e, CacheRequest request) {
            var c = e.Cached;
            return new UiNode {
                Class = c.ClassName ?? "", Name = c.Name ?? "", Type = c.ControlType, Place = VisualNumberOverlay.ToPixels(c.BoundingRectangle), Element = e,
                Load = () => {
                    using (request.Activate()) return e.FindAll(TreeScope.Children, Condition.TrueCondition).Cast<AutomationElement>().Select(x => From(x, request)).ToList();
                },
                Selected = () => {
                    object pattern;
                    return e.TryGetCurrentPattern(SelectionItemPattern.Pattern, out pattern) && ((SelectionItemPattern)pattern).Current.IsSelected;
                }
            };
        }
    }

    /// <summary>Finds the tabs of a program in its tree. A document is never entered, so nothing a page draws can pass for a tab.</summary>
    internal static class TabFinder {
        private const int MaxDepth = 16;
        /// <summary>The frame of the browser ends here at the latest, for browsers without a named tab container.</summary>
        private const double FrameDip = 80;

        /// <summary>Everything below `root` but not inside a document, nearest first.</summary>
        internal static IEnumerable<UiNode> Below(UiNode root) {
            var level = new List<UiNode> { root };
            for (int depth = 0; depth < MaxDepth && level.Count > 0; depth++) {
                var next = new List<UiNode>();
                foreach (var parent in level) {
                    foreach (var child in parent.Load()) {
                        if (child.Type == ControlType.Document) continue;
                        yield return child;
                        next.Add(child);
                    }
                }
                level = next;
            }
        }

        /// <summary>
        /// The browser's own tabs from left to right: the direct children of its tab container, or, where no
        /// container has that name, the tab items at the very top of the window.
        /// </summary>
        internal static List<UiNode> BrowserTabs(UiNode root, double scale) {
            var container = Below(root).FirstOrDefault(n => n.Type == ControlType.Tab && n.Class == "TabContainer");
            var tabs = container == null ? new List<UiNode>() : container.Load().Where(n => n.Type == ControlType.TabItem).ToList();
            if (tabs.Count == 0) {
                double shift = Math.Max(0, FrameDip * scale - BrowserTabBridge.StripHeight);
                tabs = BrowserTabBridge.Collect(root, n => n.Load(), KindOf, n => n.Place.IsEmpty ? (double?)null : n.Place.Top, root.Place.Top + shift).ToList();
            }
            return LeftToRight(tabs);
        }

        /// <summary>
        /// The open documents of WPS from left to right. Qt moves the active tab to the end of its list, so
        /// only the place tells the order. What is scrolled out of the bar cannot be clicked and is left out.
        /// </summary>
        internal static List<UiNode> DocumentTabs(UiNode root) {
            var bar = Below(root).FirstOrDefault(n => n.Class.StartsWith("KPromeTabBar", StringComparison.Ordinal));
            var area = bar == null ? null : Below(bar).FirstOrDefault(n => n.Class == "QScrollArea");
            if (area == null) return new List<UiNode>();
            return LeftToRight(Below(area).Where(n => n.Type == ControlType.Group && n.Class == "KPromeTab" && area.Place.Contains(n.Middle)));
        }

        /// <summary>The cross on a tab, or null when the browser does not show one.</summary>
        internal static UiNode CloseButton(UiNode tab) {
            return Below(tab).Where(n => n.Type == ControlType.Button).FirstOrDefault(n => n.Class == "TabCloseButton" || n.Name.Contains("关闭")
                || n.Name.IndexOf("close", StringComparison.OrdinalIgnoreCase) >= 0);
        }

        private static List<UiNode> LeftToRight(IEnumerable<UiNode> tabs) {
            return tabs.OrderBy(t => t.Place.IsEmpty ? 1 : 0).ThenBy(t => t.Place.X).ThenBy(t => t.Place.Y).ToList();
        }

        private static BrowserTabBridge.NodeKind KindOf(UiNode n) {
            return n.Type == ControlType.TabItem ? BrowserTabBridge.NodeKind.Tab : n.Type == ControlType.Document ? BrowserTabBridge.NodeKind.Page : BrowserTabBridge.NodeKind.Other;
        }

        /// <summary>Numbers from 1 for `tabs` on `window`; tabs without a place are counted but get no badge.</summary>
        internal static NumberLayer Number(IntPtr window, List<UiNode> tabs) {
            AppWindowBridge.RECT rect;
            if (!AppWindowBridge.TryGetRect(window, out rect)) return null;
            return new NumberLayer {
                Window = window, Rect = rect, Scale = AppWindowBridge.DpiScale(window),
                Marks = tabs.Select((t, i) => new NumberMark { Number = i + 1, Place = t.Place, Name = t.Name, Element = t.Element }).Where(m => !m.Place.IsEmpty).ToList()
            };
        }
    }
}
