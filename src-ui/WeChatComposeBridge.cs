using System;
using System.Collections.Generic;
using System.Drawing;
using System.Linq;

namespace OrcaVoiceV5 {
    /// <summary>
    /// The ink of a chat title and of the empty space right of it. Text reading alone could take two similar
    /// names for one; two pictures of the same title are practically identical.
    /// </summary>
    internal sealed class TitleStamp {
        private const int Shift = 3, InkStep = 60;
        private const double MaxDifference = 0.12;
        /// <summary>Place relative to the left border of the chat, so the window may move in between.</summary>
        private Rectangle _place;
        private bool[] _ink;
        private int _count;

        internal static TitleStamp Take(Bitmap image, int chatLeft, Rectangle title, int margin) {
            var r = Rectangle.FromLTRB(title.X - 2, title.Y - 2, title.Right + margin, title.Bottom + 2);
            r.Intersect(new Rectangle(0, 0, image.Width, image.Height));
            var ink = InkOf(image, r);
            return new TitleStamp { _place = new Rectangle(r.X - chatLeft, r.Y, r.Width, r.Height), _ink = ink, _count = ink.Count(b => b) };
        }

        internal bool Matches(Bitmap image, int chatLeft) {
            var wide = new Rectangle(_place.X + chatLeft - Shift, _place.Y - Shift, _place.Width + 2 * Shift, _place.Height + 2 * Shift);
            if (_count < 20 || wide.X < 0 || wide.Y < 0 || wide.Right > image.Width || wide.Bottom > image.Height) return false;
            var now = InkOf(image, wide);
            for (int dy = 0; dy <= 2 * Shift; dy++) {
                for (int dx = 0; dx <= 2 * Shift; dx++) {
                    int different = 0;
                    for (int y = 0; y < _place.Height; y++) {
                        for (int x = 0; x < _place.Width; x++) {
                            if (_ink[y * _place.Width + x] != now[(y + dy) * wide.Width + x + dx]) different++;
                        }
                    }
                    if (different <= _count * MaxDifference) return true;
                }
            }
            return false;
        }

        private static bool[] InkOf(Bitmap image, Rectangle area) {
            int stride;
            byte[] p = WeChatVision.Pixels(image, area, out stride);
            Func<int, int> grey = i => (p[i] * 29 + p[i + 1] * 150 + p[i + 2] * 77) >> 8;
            int paper = grey(0);
            var ink = new bool[area.Width * area.Height];
            for (int i = 0; i < ink.Length; i++) ink[i] = Math.Abs(grey(i * 4) - paper) > InkStep;
            return ink;
        }
    }

    /// <summary>One look at the open chat.</summary>
    internal sealed class ChatView {
        internal string Title = "";
        /// <summary>Every reading of the title, normalised.</summary>
        internal List<string> Readings = new List<string>();
        internal TitleStamp Stamp;
        /// <summary>False when `expected` was given and the title now looks different.</summary>
        internal bool LooksTheSame = true;
        internal WeChatChatLayout Layout;
    }

    /// <summary>What writing a message may do to WeChat; the self-test runs the same steps against a fake.</summary>
    internal interface IWeChatDraft {
        ChatView Look(TitleStamp expected);
        /// <summary>True while the send button is bright green, which it is only when the input box holds text.</summary>
        bool HasText(WeChatChatLayout layout);
        void FocusInput(WeChatChatLayout layout);
        void BackupClipboard();
        void PasteDraft(string text);
        void RestoreClipboard();
        void ClickSend(WeChatChatLayout layout);
        void Pause(int ms);
    }

    /// <summary>
    /// v7.0: writes a confirmed message into the open WeChat chat and, only in the mode `send`, clicks the
    /// green send button once. There is no confirm key here. Every doubt before that click ends as
    /// `not_sent`; whatever cannot be told after it ends as `unknown`, and nothing is ever tried twice.
    /// </summary>
    internal static class WeChatComposeBridge {
        internal const string NotSent = "not_sent", Unknown = "unknown";
        private const int HardTimeoutMs = 8000, SettleMs = 120, FillPolls = 6, SentPolls = 12;

        // The chat the user saw on the card. Requests run one at a time.
        private static ChatView _seen;

        internal static OrcaBridgeResult Run(ComposeDto dto, Func<bool> cancelled, out string title) {
            string found = "";
            var result = AppWindowBridge.RunSerialized("wechat_compose", HardTimeoutMs, cancelled, step => {
                // Editing the text on the card takes the focus; the user has just confirmed, so WeChat may come back.
                IntPtr main = AppWindowBridge.IsOwn(AppWindowBridge.Foreground())
                    ? AppWindowBridge.ActivateTarget(Target(), step) : AppWindowBridge.RequireFront(Target(), step);
                WeChatLiveSurface.RequireWeChatProcess(main);
                var chat = new LiveDraft(main, step);
                if (dto.Mode == "probe") {
                    _seen = ProbeCore(chat);
                    found = _seen.Title;
                    return;
                }
                bool send = dto.Mode == "send";
                if (!send && dto.Mode != "fill") throw new SwitchStopException(NotSent, "不支持的操作");
                step.Finish("ok", DeliverCore(chat, _seen, dto.Recipient, dto.Text, send));
            });
            title = found;
            // Anything that stopped before the work began, such as another window in front, sent nothing.
            if (!result.Ok && result.Status != Unknown && result.Status != "timeout" && result.Status != "failed") result.Status = NotSent;
            return result;
        }

        internal static SwitchAppDto Target() {
            return new SwitchAppDto {
                TargetId = "wechat", Label = "微信", Processes = new[] { "WeChat", "Weixin" },
                WindowClasses = new[] { "WeChatMainWndForPC" }, WindowTitles = new[] { "微信", "WeChat", "Weixin" }
            };
        }

        internal static ChatView ProbeCore(IWeChatDraft chat) {
            var view = chat.Look(null);
            if (view.Layout == null) throw new SwitchStopException("no_input_box", "当前微信未打开聊天输入框");
            if (view.Title.Length == 0 || view.Stamp == null) throw new SwitchStopException("no_title", "没有看清微信聊天标题，请先打开一个聊天");
            return view;
        }

        /// <summary>Returns the receipt. Throws `not_sent` or, once the send button was clicked, `unknown`.</summary>
        internal static string DeliverCore(IWeChatDraft chat, ChatView seen, string recipient, string text, bool send) {
            bool clicked = false;
            try {
                if (seen == null || seen.Title != recipient || string.IsNullOrWhiteSpace(text)) throw new SwitchStopException(NotSent, "收件人没有核对过，请重说");
                var layout = RequireSameChat(chat, seen, null);
                if (chat.HasText(layout)) throw new SwitchStopException(NotSent, "微信输入框里已有内容，请先清空");
                chat.BackupClipboard();
                try {
                    chat.FocusInput(layout);
                    chat.Pause(SettleMs);
                    chat.PasteDraft(text);
                    if (!WaitFor(chat, layout, true, FillPolls)) throw new SwitchStopException(NotSent, "没有填进微信输入框，请看一眼微信");
                } finally {
                    chat.RestoreClipboard();
                }
                // The last picture decides about both the name and, before the click, the button.
                var last = RequireSameChat(chat, seen, layout);
                if (!chat.HasText(last)) throw new SwitchStopException(NotSent, "发送按钮没有亮起，内容留在输入框里");
                if (!send) return "已填入，未发送";
                chat.ClickSend(last);
                clicked = true;
                if (!WaitFor(chat, last, false, SentPolls)) throw new SwitchStopException(Unknown, "已点发送，但没有看到结果");
                return "已发送";
            } catch (SwitchStopException stop) {
                // A stop inside the click itself happens before the mouse moves, except when Windows took only a part of it.
                throw new SwitchStopException(clicked || stop.Status == Unknown || stop.Status == "input_blocked" && send ? Unknown : NotSent, stop.Message);
            }
        }

        private static WeChatChatLayout RequireSameChat(IWeChatDraft chat, ChatView seen, WeChatChatLayout before) {
            var now = chat.Look(seen.Stamp);
            string left = before == null ? "，已停止" : "，没有发送。文字可能填进了别的输入框，请看一眼微信";
            if (now.Layout == null) throw new SwitchStopException(NotSent, "没有看清微信输入框" + left);
            if (!now.LooksTheSame || !now.Readings.Intersect(seen.Readings).Any()) throw new SwitchStopException(NotSent, "微信聊天标题和预览时不一样" + left);
            if (before != null && !SameButton(before.Anchor, now.Layout.Anchor)) throw new SwitchStopException(NotSent, "微信界面还在变化" + left);
            return now.Layout;
        }

        /// <summary>Labels are read slightly differently each time, so only their middles are compared.</summary>
        internal static bool SameButton(Rectangle a, Rectangle b) {
            return Math.Abs(a.X + a.Width / 2 - b.X - b.Width / 2) <= a.Width / 3 && Math.Abs(a.Y + a.Height / 2 - b.Y - b.Height / 2) <= a.Height / 2;
        }

        private static bool WaitFor(IWeChatDraft chat, WeChatChatLayout layout, bool text, int polls) {
            for (int i = 0; i < polls; i++) {
                chat.Pause(SettleMs);
                if (chat.HasText(layout) == text) return true;
            }
            return false;
        }

        /// <summary>
        /// Share of filled green on and around the button. The idle one has a pale label on grey. `send` may
        /// still be the place of the pale label, of which the bright pill covers a little more than half.
        /// </summary>
        internal static bool IsBrightGreen(Bitmap image, Rectangle send) {
            var r = Rectangle.Inflate(send, send.Height / 5, send.Height / 5);
            r.Intersect(new Rectangle(0, 0, image.Width, image.Height));
            if (r.Width <= 0 || r.Height <= 0) return false;
            int stride, green = 0;
            byte[] p = WeChatVision.Pixels(image, r, out stride);
            for (int i = 0; i < p.Length; i += 4) {
                if (WeChatChatLayout.IsButtonGreen(p[i + 2], p[i + 1], p[i])) green++;
            }
            return green >= p.Length / 4 * 0.35;
        }

        /// <summary>The first text right of the chat's left border in its header.</summary>
        internal static ScreenLine ReadTitle(Bitmap image, WeChatChatLayout layout, double scale) {
            double width = image.Width, k = scale / 1.5;
            float x = (float)((layout.ChatLeft + 6 * k) / width);
            var region = new RectangleF(x, 0, (float)(Math.Min(layout.ChatRight, layout.ChatLeft + 700 * k) / width) - x, (float)(layout.HeaderBottom / (double)image.Height));
            Func<ScreenLine, bool> place = l => l.X * width <= layout.ChatLeft + 60 * k && l.Bottom * image.Height <= layout.HeaderBottom + 1;
            var plain = WeChatVision.ReadBoth(image, region).Where(place).Where(WeChatChatLayout.IsTitle).OrderBy(l => l.X).FirstOrDefault();
            var rows = WeChatVision.ReadRows(image, region, scale, place, l => l.Texts.Count > 0).Where(WeChatChatLayout.IsTitle).OrderBy(l => l.X).FirstOrDefault();
            if (plain == null || rows == null) return plain ?? rows;
            // Two readings of one line: the longer text is the better name on the card, both count for the comparison.
            var best = plain.Text.Length >= rows.Text.Length ? plain : rows;
            foreach (string t in (best == plain ? rows : plain).Texts) best.Text = t;
            return best;
        }

        internal static ChatView ViewOf(Bitmap image, double scale, TitleStamp expected) {
            var view = new ChatView { Layout = WeChatChatLayout.Find(image, scale) };
            if (view.Layout == null) return view;
            var title = ReadTitle(image, view.Layout, scale);
            if (title != null) {
                view.Title = title.Text.Trim();
                view.Readings = title.Texts.Select(WeChatSearchLogic.Normalize).Where(t => t.Length > 0).Distinct().ToList();
                if (expected == null) {
                    var box = new Rectangle((int)(title.X * image.Width), (int)(title.Y * image.Height), (int)(title.W * image.Width), (int)(title.H * image.Height));
                    view.Stamp = TitleStamp.Take(image, view.Layout.ChatLeft, box, (int)(30 * scale));
                }
            }
            view.LooksTheSame = expected == null || expected.Matches(image, view.Layout.ChatLeft);
            return view;
        }

        private sealed class LiveDraft : IWeChatDraft {
            private readonly WeChatLiveSurface _surface;
            private readonly double _scale;

            internal LiveDraft(IntPtr main, SwitchStep step) {
                _surface = new WeChatLiveSurface(main, step, false);
                _scale = AppWindowBridge.DpiScale(main);
            }

            public ChatView Look(TitleStamp expected) {
                using (var image = _surface.CaptureMain()) return ViewOf(image, _scale, expected);
            }

            public bool HasText(WeChatChatLayout layout) {
                using (var image = _surface.CaptureMain()) return IsBrightGreen(image, layout.Send);
            }

            public void FocusInput(WeChatChatLayout layout) {
                ClickAt(layout.Focus.X, layout.Focus.Y);
                _surface.ForgetOwnClick();
            }

            public void ClickSend(WeChatChatLayout layout) {
                // Whoever typed or clicked meanwhile may have changed the text that was confirmed.
                _surface.RequireHandsOff();
                ClickAt(layout.Send.X + layout.Send.Width / 2, layout.Send.Y + layout.Send.Height / 2);
            }

            private void ClickAt(int x, int y) {
                var r = _surface.Rect;
                _surface.Click(new ScreenLine { X = (x + 0.5) / (r.Right - r.Left), Y = (y + 0.5) / (r.Bottom - r.Top) });
            }

            public void BackupClipboard() { _surface.BackupClipboard(); }
            public void PasteDraft(string text) { _surface.PasteDraft(text); }
            public void RestoreClipboard() { _surface.RestoreClipboard(); }
            public void Pause(int ms) { _surface.Pause(ms); }
        }
    }
}
