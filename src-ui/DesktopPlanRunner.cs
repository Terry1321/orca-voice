using System;
using System.Collections.Generic;
using System.Drawing;

namespace OrcaVoiceV5 {
    internal sealed class PlanStepDto {
        public string Tool = "";
        /// <summary>Direction, number, tab, address or search text.</summary>
        public string Value = "";
        /// <summary>`left` or empty.</summary>
        public string Pane = "";
        /// <summary>Only for `focus_app`.</summary>
        public SwitchAppDto Target;
    }

    /// <summary>v7.0 `run_plan`: steps the core has already checked. `App` is the bar they were asked for on.</summary>
    internal sealed class PlanDto {
        public ulong Epoch = 0;
        public string App = "";
        public List<PlanStepDto> Steps = new List<PlanStepDto>();
    }

    /// <summary>v7.0 `wechat_compose`: `probe`, `fill` or `send`.</summary>
    internal sealed class ComposeDto {
        public ulong Epoch = 0;
        public string Mode = "";
        public string Recipient = "";
        public string Text = "";
    }

    /// <summary>
    /// v7.0: carries out the steps of one plan in order and stops at the first one that fails. It decides
    /// nothing: what may be done was settled by the policy gate in the core.
    /// </summary>
    internal static class DesktopPlanRunner {
        private const int HardTimeoutMs = 8000;

        internal sealed class Outcome {
            internal OrcaBridgeResult Result;
            /// <summary>The program in front afterwards: wechat, browser, screen or empty.</summary>
            internal string App = "";
            /// <summary>Numbers to show from now on; null for none.</summary>
            internal NumberLayer Numbers;
        }

        /// <summary>`shown` are the numbers on the screen when the request arrived.</summary>
        internal static Outcome Run(PlanDto plan, NumberLayer shown, Func<bool> cancelled) {
            var outcome = new Outcome { Numbers = shown };
            outcome.Result = AppWindowBridge.RunSerialized("run_plan", HardTimeoutMs, cancelled, step => {
                foreach (var s in plan.Steps) {
                    step.Check();
                    RequireSeen(s, outcome.Numbers, shown);
                    outcome.Numbers = RunStep(plan, s, outcome.Numbers, step);
                }
                outcome.App = FrontApp();
            });
            // A failed step may have moved things; old numbers must not survive it.
            if (!outcome.Result.Ok) outcome.Numbers = null;
            return outcome;
        }

        /// <summary>Numbers made by an earlier step of the same request were never on the screen when the user spoke.</summary>
        internal static void RequireSeen(PlanStepDto s, NumberLayer now, NumberLayer shown) {
            if (s.Tool == "click_number" && !ReferenceEquals(now, shown)) throw new SwitchStopException("numbers_changed", "编号变了，请看一眼再说「点 N」");
        }

        private static NumberLayer RunStep(PlanDto plan, PlanStepDto s, NumberLayer shown, SwitchStep step) {
            int number;
            int.TryParse(s.Value, out number);
            switch (s.Tool) {
                case "hide_numbers":
                    step.Finish("ok", "编号已隐藏");
                    return null;
                case "focus_app":
                    if (s.Target == null) throw new SwitchStopException("failed", "没有指定软件");
                    AppWindowBridge.Activate(s.Target, step);
                    step.Finish("ok", "已切到" + s.Target.Label);
                    return null;
                case "show_numbers":
                    return ShowNumbers(step);
                case "click_number":
                    UiaElementScanner.Click(shown, number, step);
                    return null;
                case "focus_input":
                    UiaElementScanner.FocusInput(Front(), step);
                    return null;
                case "scroll_region":
                    return ScrollFront(s.Value, s.Pane == "left", shown != null, step);
                case "switch_tab":
                    BrowserTabBridge.SwitchTab(BrowserFor(plan, step), s.Value, step);
                    return null;
                case "new_tab":
                    BrowserNavBridge.NewTab(step);
                    return null;
                case "open_url":
                    BrowserNavBridge.OpenUrl(s.Value, step);
                    return null;
                case "search_web":
                    BrowserNavBridge.Search(s.Value, step);
                    return null;
                case "wechat_list_scroll":
                    return WeChatListScanner.Scroll(WeChatFor(plan, step), s.Value, step);
                case "wechat_open_visible_row":
                    return WeChatListScanner.Open(WeChatFor(plan, step), number, shown, step);
                case "wechat_chat_scroll":
                    WeChatChatActions.RunOn(WeChatFor(plan, step), s.Value, step);
                    return shown;
                case "wechat_focus_input":
                    WeChatChatActions.RunOn(WeChatFor(plan, step), "focus", step);
                    return shown;
            }
            throw new SwitchStopException("failed", "不支持的操作");
        }

        /// <summary>On its own bar the program must already be in front; asked for by name it may be raised.</summary>
        private static IntPtr Raise(SwitchAppDto target, bool onItsBar, SwitchStep step) {
            return onItsBar ? AppWindowBridge.RequireFront(target, step) : AppWindowBridge.ActivateTarget(target, step);
        }

        private static IntPtr WeChatFor(PlanDto plan, SwitchStep step) {
            IntPtr main = Raise(WeChatComposeBridge.Target(), plan.App == "wechat", step);
            WeChatLiveSurface.RequireWeChatProcess(main);
            return main;
        }

        private static IntPtr BrowserFor(PlanDto plan, SwitchStep step) {
            return Raise(BrowserNavBridge.Target(), plan.App == "browser", step);
        }

        private static IntPtr Front() {
            IntPtr h = AppWindowBridge.Foreground();
            if (h == IntPtr.Zero || AppWindowBridge.IsOwn(h) || AppWindowBridge.IsShell(h)) {
                throw new SwitchStopException("no_window", "请先切到要操作的软件");
            }
            return h;
        }

        private static NumberLayer ShowNumbers(SwitchStep step) {
            IntPtr front = Front();
            var layer = FrontApp() == "wechat" ? WeChatListScanner.Read(front, step) : UiaElementScanner.Scan(front, step);
            step.Finish("ok", "已标出 1 到 " + layer.Marks.Count + "，说「点 1」");
            return layer;
        }

        private static NumberLayer ScrollFront(string direction, bool left, bool numbered, SwitchStep step) {
            if (Array.IndexOf(WeChatChatActions.Directions, direction) < 0) throw new SwitchStopException("failed", "不支持的滚动方向");
            IntPtr front = Front();
            string app = FrontApp();
            if (app == "wechat") {
                if (left) return WeChatListScanner.Scroll(front, direction, step);
                WeChatChatActions.RunOn(front, direction, step);
                return null;
            }
            AppWindowBridge.RECT r;
            if (!AppWindowBridge.TryGetRect(front, out r)) throw new SwitchStopException("capture_failed", "无法读取窗口位置，已停止");
            int width = r.Right - r.Left, height = r.Bottom - r.Top;
            var watched = left ? new Rectangle(0, height / 6, width / 4, height * 3 / 4) : new Rectangle(width / 4, height / 6, width * 7 / 10, height * 3 / 4);
            bool moved = new WheelScroll {
                Window = front, Rect = r, Step = step,
                At = new Point(left ? width / 8 : width / 2, height / 2), Watched = watched,
                PageNotches = BrowserTabBridge.PageNotches(height, AppWindowBridge.DpiScale(front)),
                EdgeNotches = 60, EdgeBursts = 8, UntilStill = true,
                Capture = () => WeChatVision.Capture(front, width, height)
            }.Run(direction);
            string receipt = WeChatChatActions.ScrollReceipt(direction, moved, "，或这里不能滚动");
            step.Finish(moved ? "ok" : "at_boundary", receipt);
            if (!numbered) return null;
            return UiaElementScanner.Scan(front, step);
        }

        internal static string FrontApp() {
            IntPtr h = AppWindowBridge.Foreground();
            if (h == IntPtr.Zero || AppWindowBridge.IsOwn(h) || AppWindowBridge.IsShell(h)) return "";
            return AppOf(AppWindowBridge.ProcessOf(h));
        }

        internal static string AppOf(string process) {
            switch (process) {
                case "":
                    return "";
                case "wechat":
                case "weixin":
                    return "wechat";
                case "chrome":
                case "msedge":
                    return "browser";
                case "orca":
                    return "orca";
            }
            return "screen";
        }
    }
}
