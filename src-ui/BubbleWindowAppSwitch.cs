using System;
using System.Threading;

namespace OrcaVoiceV5 {
    internal sealed partial class BubbleWindow {
        internal void HandleSwitchApp(SwitchAppDto dto) {
            RunSwitch(dto, "switch_app", AppWindowBridge.SwitchTo);
        }

        internal void HandleOpenWechatContact(SwitchAppDto dto) {
            RunSwitch(dto, "wechat_contact", WeChatContactBridge.OpenChat);
        }

        private void RunSwitch(SwitchAppDto dto, string action, Func<SwitchAppDto, Func<bool>, OrcaBridgeResult> run) {
            if (dto == null) return;
            // The user asked for another window, so nothing may pull the old one back afterwards.
            _prevForeground = IntPtr.Zero;
            _focusWasActivated = false;
            ulong ep = dto.Epoch;
            Func<bool> cancelled = () => {
                var c = _current;
                return c != null && (c.Epoch > ep || (c.Epoch == ep && c.State != "switching_app"));
            };
            ThreadPool.QueueUserWorkItem(_ => {
                var r = run(dto, cancelled);
                if (_ipc != null) _ipc.SendOrcaActionResult(ep, action, r.Ok, r.Status, "", r.Detail);
            });
        }
    }
}
