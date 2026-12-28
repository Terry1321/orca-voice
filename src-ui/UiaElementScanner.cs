using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Linq;
using System.Threading;
using System.Windows.Automation;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0: numbers up to 30 things that can be clicked in the window in front, read through UI Automation.
    /// Buttons that send, publish, agree, pay or delete never get a number, nor does a button without a
    /// name. Names are looked at but never logged.
    /// </summary>
    internal static class UiaElementScanner {
        internal const int MaxMarks = 30;
        private const int BudgetMs = 250;
        private const int MaxDepth = 40;
        private static readonly string[] Dangerous = {
            "发送", "提交", "支付", "付款", "下单", "购买", "删除", "转账", "注销", "清空", "卸载",
            "send", "submit", "pay", "buy", "purchase", "delete", "remove", "checkout", "uninstall"
        };
        /// <summary>Also ordinary words of a headline, so on links and rows they count in short names only.</summary>
        private static readonly string[] Committing = {
            "发布", "发表", "确定", "确认", "同意", "批准", "通过", "移除", "清除", "退出", "解散", "结算", "转发", "回复", "合并", "部署",
            "授权", "允许", "接受", "充值", "提现", "重置", "拉黑", "是", "好",
            "post", "publish", "ok", "confirm", "merge", "deploy", "approve", "order", "accept", "agree", "allow", "authorize", "reply",
            "forward", "share", "clear", "reset", "transfer", "withdraw", "logout", "signout", "yes"
        };
        private static readonly string[] CommittingPairs = { "log out", "sign out", "log off", "place order", "check out" };
        private const int ShortName = 12;
        private static readonly string[] WindowButtons = { "关闭", "最小化", "最大化", "还原", "close", "minimize", "maximize", "restore" };
        private static readonly ControlType[] Clickable = {
            ControlType.TabItem, ControlType.Button, ControlType.Hyperlink, ControlType.ListItem, ControlType.MenuItem, ControlType.Edit
        };

        /// <summary>What the scan needs to know about one element.</summary>
        internal sealed class Item {
            internal Rectangle Place;
            internal string Name = "";
            internal bool InPage, IsEdit, IsButton, IsLink;
            internal AutomationElement Element;
        }

        /// <summary>`page`: only what a web page shows, and never the frame around it.</summary>
        internal static NumberLayer Scan(IntPtr window, SwitchStep step, bool page = false) {
            AppWindowBridge.RECT rect;
            if (!AppWindowBridge.TryGetRect(window, out rect)) throw new SwitchStopException("capture_failed", "无法读取窗口位置，已停止");
            double scale = AppWindowBridge.DpiScale(window);
            var bounds = Rectangle.FromLTRB(rect.Left, rect.Top, rect.Right, rect.Bottom);
            Func<List<Item>> read = () => Pick(Walk(window, bounds, scale).Where(f => f.InPage || !page).ToList(), scale);
            var picked = read();
            // A browser builds its tree only after somebody asked for it the first time.
            for (int i = 0; i < 2 && picked.Count < 3; i++) {
                step.WaitUntil(() => false, 250);
                picked = read();
            }
            UiLogger.Info("Numbers", "elements=" + picked.Count);
            if (picked.Count == 0) throw new SwitchStopException("no_elements", page ? "网页里没有找到可编号的内容" : "这个软件没有提供可编号的按钮");
            return new NumberLayer {
                Window = window, Rect = rect, Scale = scale, IsPage = page,
                Marks = picked.Select((p, i) => new NumberMark { Number = i + 1, Place = p.Place, Name = p.Name, Element = p.Element }).ToList()
            };
        }

        /// <summary>Everything found until the time is up; a slow program yields fewer numbers, not a wait.</summary>
        private static List<Item> Walk(IntPtr window, Rectangle bounds, double scale) {
            var found = new List<Item>();
            var clock = Stopwatch.StartNew();
            var worker = new Thread(() => {
                try {
                    var request = new CacheRequest();
                    foreach (var p in new[] { AutomationElement.ControlTypeProperty, AutomationElement.BoundingRectangleProperty, AutomationElement.NameProperty,
                        AutomationElement.IsEnabledProperty, AutomationElement.IsOffscreenProperty }) request.Add(p);
                    using (request.Activate()) Visit(AutomationElement.FromHandle(window), false, 0, bounds, scale, found, clock);
                } catch (Exception ex) {
                    UiLogger.Warn("Numbers", "walk ended early: " + ex.GetType().Name);
                }
            });
            worker.IsBackground = true;
            worker.Start();
            // The walk itself stops at the budget; the rest is for one call that is still under way.
            worker.Join(BudgetMs + 100);
            lock (found) return found.ToList();
        }

        private static void Visit(AutomationElement parent, bool inPage, int depth, Rectangle bounds, double scale, List<Item> found, Stopwatch clock) {
            if (depth > MaxDepth || clock.ElapsedMilliseconds > BudgetMs) return;
            foreach (AutomationElement e in parent.FindAll(TreeScope.Children, Condition.TrueCondition)) {
                if (clock.ElapsedMilliseconds > BudgetMs) return;
                var type = e.Cached.ControlType;
                if (type == ControlType.TitleBar || type == ControlType.ScrollBar) continue;
                var place = VisualNumberOverlay.ToPixels(e.Cached.BoundingRectangle);
                // Groups without a size of their own may still hold visible things.
                if (!place.IsEmpty && !bounds.IntersectsWith(place)) continue;
                bool page = inPage || type == ControlType.Document;
                if (Array.IndexOf(Clickable, type) >= 0 && e.Cached.IsEnabled && !e.Cached.IsOffscreen && Fits(place, bounds, scale)) {
                    lock (found) found.Add(new Item { Place = place, Name = e.Cached.Name ?? "", InPage = page, IsEdit = type == ControlType.Edit,
                        IsButton = type == ControlType.Button || type == ControlType.MenuItem, IsLink = type == ControlType.Hyperlink, Element = e });
                }
                Visit(e, page, depth + 1, bounds, scale, found, clock);
            }
        }

        /// <summary>Its middle is on the window and it is neither a speck nor the whole window.</summary>
        internal static bool Fits(Rectangle place, Rectangle bounds, double scale) {
            return place.Width >= 8 * scale && place.Height >= 8 * scale && bounds.Contains(place.X + place.Width / 2, place.Y + place.Height / 2)
                && (double)place.Width * place.Height <= 0.6 * bounds.Width * bounds.Height;
        }

        private static readonly char[] Separators = { ' ', '-', '_', '.', ',', ':', '(', ')', '/', '&', '!', '?', '\u00A0', '\n', '\r', '\t', '…', '+' };

        internal static bool IsDangerous(string name) {
            string n = (name ?? "").Trim().ToLowerInvariant();
            if (Array.IndexOf(WindowButtons, n) >= 0) return true;
            // Latin words must stand alone: 「Display」 is not 「pay」.
            var words = n.Split(Separators, StringSplitOptions.RemoveEmptyEntries);
            return Names(Dangerous, n, words);
        }

        private static bool Names(string[] list, string name, string[] words) {
            return list.Any(d => d[0] < 128 ? words.Contains(d) : d.Length == 1 ? name == d : name.Contains(d));
        }

        /// <summary>A click on it can be taken back, as far as its name tells.</summary>
        internal static bool MayClick(Item item) {
            string n = (item.Name ?? "").Trim().ToLowerInvariant();
            // Nobody can tell what an unnamed button does.
            if (n.Length == 0) return !item.IsButton && !item.IsLink;
            if (IsDangerous(n)) return false;
            var words = n.Split(Separators, StringSplitOptions.RemoveEmptyEntries);
            bool isShort = n.Length <= ShortName || n[0] < 128 && words.Length <= 3;
            if (item.IsEdit || !item.IsButton && !isShort) return true;
            return !Names(Committing, n, words) && !CommittingPairs.Any((" " + string.Join(" ", words) + " ").Contains);
        }

        /// <summary>A web page wins over the frame around it. Of two things at one place the smaller one stays.</summary>
        internal static List<Item> Pick(List<Item> found, double scale) {
            var usable = found.Where(MayClick).ToList();
            if (usable.Any(f => f.InPage)) usable = usable.Where(f => f.InPage).ToList();
            var kept = new List<Item>();
            foreach (var f in usable.OrderBy(f => (double)f.Place.Width * f.Place.Height)) {
                if (!kept.Any(k => Near(k.Place, f.Place, scale))) kept.Add(f);
            }
            double line = 12 * scale;
            return kept.OrderBy(k => Math.Floor(k.Place.Y / line)).ThenBy(k => k.Place.X).Take(MaxMarks).ToList();
        }

        /// <summary>The same place, or a list row that holds little more than the link inside it.</summary>
        private static bool Near(Rectangle small, Rectangle large, double scale) {
            double dx = Math.Abs(small.X + small.Width / 2.0 - large.X - large.Width / 2.0), dy = Math.Abs(small.Y + small.Height / 2.0 - large.Y - large.Height / 2.0);
            return dx <= 6 * scale && dy <= 6 * scale
                || large.Contains(small) && dy <= 6 * scale && small.Width >= large.Width * 0.5;
        }

        internal static void Click(NumberLayer shown, int number, SwitchStep step) {
            if (shown == null || shown.IsWeChatList) throw new SwitchStopException("no_numbers", "还没有编号，请先说「显示编号」");
            var mark = shown.Find(number);
            if (mark == null) throw new SwitchStopException("no_such_number", "没有编号 " + number);
            Action check = () => {
                // Last of all the window, because asking the element takes a moment.
                if (!VisualNumberOverlay.IsUntouched(mark)) throw new SwitchStopException("page_changed", "页面变了，请重新说「显示编号」");
                if (!shown.WindowUnchanged()) throw new SwitchStopException("window_moved", "窗口变了，请重新说「显示编号」");
            };
            check();
            NativeInput.ClickAt(shown.Window, mark.Place.X + mark.Place.Width / 2, mark.Place.Y + mark.Place.Height / 2, step, check);
            step.Finish("ok", "已点击 " + number);
        }

        /// <summary>The largest text field, inside the page when there is one.</summary>
        internal static void FocusInput(IntPtr window, SwitchStep step) {
            AppWindowBridge.RECT rect;
            if (!AppWindowBridge.TryGetRect(window, out rect)) throw new SwitchStopException("capture_failed", "无法读取窗口位置，已停止");
            var edits = Walk(window, Rectangle.FromLTRB(rect.Left, rect.Top, rect.Right, rect.Bottom), AppWindowBridge.DpiScale(window)).Where(f => f.IsEdit).ToList();
            var best = edits.OrderByDescending(f => f.InPage).ThenByDescending(f => (double)f.Place.Width * f.Place.Height).FirstOrDefault();
            if (best == null) throw new SwitchStopException("no_input", "没有找到输入框，可说「显示编号」再点");
            step.Check();
            if (!AppWindowBridge.IsInFront(window)) throw new SwitchStopException("focus_lost", "窗口失去焦点，已停止");
            string done = WeChatLiveSurface.RunLimited(() => {
                best.Element.SetFocus();
                return "ok";
            }, 700);
            if (done == null) throw new SwitchStopException("no_input", "输入框没有响应，可说「显示编号」再点");
            step.Finish("ok", "光标已放进输入框");
        }
    }
}
