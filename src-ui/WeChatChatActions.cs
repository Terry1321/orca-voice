using System;
using System.Drawing;

namespace OrcaVoiceV5 {
    /// <summary>What the actions may do to WeChat: look, one left click, and turn the wheel. No keyboard at all.</summary>
    internal interface IWeChatChat {
        /// <summary>Null when the open chat shows no input box.</summary>
        WeChatChatLayout FindLayout();
        /// <summary>The send button as it is right now; null when it is gone.</summary>
        Rectangle? FindSend();
        void Click(Point at);
        /// <summary>True when the messages moved.</summary>
        bool ScrollHistory(WeChatChatLayout layout, string direction);
    }

    /// <summary>
    /// v6.3.1: puts the text cursor into the input box of the open chat, or scrolls its messages. It never
    /// types, pastes or confirms anything, and it does nothing unless the send button was recognised, whose
    /// place tells where not to click.
    /// </summary>
    internal static class WeChatChatActions {
        private const int HardTimeoutMs = 5000;
        internal static readonly string[] Directions = { "up", "down", "top", "bottom" };

        internal static OrcaBridgeResult Run(SwitchAppDto dto, Func<bool> cancelled) {
            return AppWindowBridge.RunSerialized("app_control", HardTimeoutMs, cancelled, step => {
                IntPtr main = dto.Raise ? AppWindowBridge.ActivateTarget(dto, step) : AppWindowBridge.RequireFront(dto, step);
                WeChatLiveSurface.RequireWeChatProcess(main);
                RunOn(main, dto.Action, step);
            });
        }

        internal static void RunOn(IntPtr main, string action, SwitchStep step) {
            RunCore(new LiveChat(main, step), action, step.Finish);
        }

        internal static void RunCore(IWeChatChat chat, string action, Action<string, string> finish) {
            bool focus = action == "focus";
            if (!focus && Array.IndexOf(Directions, action) < 0) throw new SwitchStopException("failed", "不支持的微信操作");
            var layout = chat.FindLayout();
            if (layout == null) throw new SwitchStopException("no_input_box", "当前微信未打开聊天输入框");
            if (!focus) {
                bool moved = chat.ScrollHistory(layout, action);
                finish(moved ? "ok" : "at_boundary", ScrollReceipt(action, moved, ""));
                return;
            }
            // A pane that is still changing is not clicked.
            var again = chat.FindSend();
            if (again == null || !layout.SamePlace(again.Value)) {
                throw new SwitchStopException("layout_changed", "微信界面还在变化，已停止，请重试");
            }
            chat.Click(layout.Focus);
            finish("ok", "光标已聚焦微信输入框");
        }

        internal static string ScrollReceipt(string direction, bool moved, string otherwise) {
            bool up = direction == "up" || direction == "top";
            if (!moved) return (up ? "已到顶部" : "已到底部") + otherwise;
            if (direction == "top") return "已滚向顶部";
            if (direction == "bottom") return "已滚向底部";
            return up ? "已向上翻页" : "已向下翻页";
        }

        private sealed class LiveChat : IWeChatChat {
            private readonly IntPtr _main;
            private readonly SwitchStep _step;
            private readonly WeChatLiveSurface _surface;
            private readonly double _scale;

            internal LiveChat(IntPtr main, SwitchStep step) {
                _main = main;
                _step = step;
                _surface = new WeChatLiveSurface(main, step, false);
                _scale = AppWindowBridge.DpiScale(main);
            }

            public WeChatChatLayout FindLayout() {
                using (var image = _surface.CaptureMain()) return WeChatChatLayout.Find(image, _scale);
            }

            public Rectangle? FindSend() {
                using (var image = _surface.CaptureMain()) return WeChatChatLayout.FindSend(image, _scale);
            }

            public void Click(Point at) {
                var r = _surface.Rect;
                double w = r.Right - r.Left, h = r.Bottom - r.Top;
                // The middle of the pixel, so rounding in the click cannot move it.
                _surface.Click(new ScreenLine { X = (at.X + 0.5) / w, Y = (at.Y + 0.5) / h });
            }

            public bool ScrollHistory(WeChatChatLayout layout, string direction) {
                return new WheelScroll {
                    Window = _main, Rect = _surface.Rect, Step = _step,
                    At = layout.Scroll, Watched = layout.History, PageNotches = layout.PageNotches,
                    EdgeNotches = 12, EdgeBursts = 3,
                    Capture = _surface.CaptureMain
                }.Run(direction);
            }
        }
    }
}
