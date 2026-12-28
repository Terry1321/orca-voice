using System;
using System.Threading;

namespace OrcaVoiceV5 {
    internal sealed partial class BubbleWindow {
        internal void HandleSwitchApp(SwitchAppDto dto) {
            VisualNumberOverlay.Clear();
            RunSwitch(dto, "switch_app", AppWindowBridge.SwitchTo);
        }

        internal void HandleOpenWechatContact(SwitchAppDto dto) {
            VisualNumberOverlay.Clear();
            RunSwitch(dto, "wechat_contact", WeChatContactBridge.OpenChat);
        }

        internal void HandleAppControl(SwitchAppDto dto) {
            if (dto == null) return;
            if (dto.TargetId == "wechat") RunSwitch(dto, "app_control", WeChatChatActions.Run);
            else {
                // The page changes, so its numbers are read again when there were any.
                bool numbered = VisualNumberOverlay.Current != null;
                VisualNumberOverlay.Clear();
                RunSwitch(dto, "app_control", BrowserTabBridge.Run, numbered);
            }
        }

        /// <summary>Compact bars for WeChat, the browser and, since v7.0, any other program.</summary>
        internal static bool IsAppBar(string state) { return state == "reading_wechat" || state == "reading_browser" || state == "reading_screen"; }

        private void RunSwitch(SwitchAppDto dto, string action, Func<SwitchAppDto, Func<bool>, OrcaBridgeResult> run, bool renumber = false) {
            if (dto == null) return;
            // The user asked for another window, so nothing may pull the old one back afterwards.
            _prevForeground = IntPtr.Zero;
            _focusWasActivated = false;
            ulong ep = dto.Epoch;
            Func<bool> cancelled = () => {
                var c = _current;
                return c != null && (c.Epoch > ep || (c.Epoch == ep && c.State != "switching_app" && !(action == "app_control" && IsAppBar(c.State))));
            };
            ThreadPool.QueueUserWorkItem(_ => {
                var r = run(dto, cancelled);
                if (_ipc != null) _ipc.SendOrcaActionResult(ep, action, r.Ok, r.Status, "", r.Detail);
                if (!renumber || !r.Ok || cancelled()) return;
                var plan = new PlanDto { Epoch = ep, App = "browser" };
                plan.Steps.Add(new PlanStepDto { Tool = "show_numbers" });
                var numbers = DesktopPlanRunner.Run(plan, null, cancelled).Numbers;
                Dispatcher.BeginInvoke(new Action(() => { if (!cancelled()) ShowNumbers(numbers); }));
            });
        }
    }
}
