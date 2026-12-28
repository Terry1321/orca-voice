using System;
using System.Threading;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v7.0: the card on which a WeChat message is confirmed, the numbered list of bookmarks, and the
    /// requests that act on other windows.
    /// </summary>
    internal sealed partial class BubbleWindow {
        private const string DraftHint = "核对收件人与内容：说「确认发送」发出，「继续说」接着加，或「填入」仅填输入框";

        private StackPanel _draftPanel;
        private TextBlock _draftTarget;
        private TextBlock _draftHint;
        private TextBox _draftBox;
        private Button _draftSendBtn, _draftFillBtn;
        private VoiceCaptionBar _draftCaptionBar;
        private StackPanel _choiceStack;
        private Border _listenBeforeBox, _nyCustomBeforeBox;
        private TextBlock _listenBefore, _nyCustomBefore;
        /// <summary>True from the moment a message is handed to WeChat until the next state arrives.</summary>
        private bool _composing;

        private void BuildDraftPanel() {
            _draftPanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };
            _draftTarget = new TextBlock {
                FontSize = 12.5, FontWeight = FontWeights.SemiBold, Foreground = GlassTheme.AccentGreen, TextTrimming = TextTrimming.CharacterEllipsis
            };
            _draftPanel.Children.Add(new Border {
                Background = new SolidColorBrush(Color.FromArgb(0x22, 0x1A, 0x7A, 0x39)), CornerRadius = new CornerRadius(11),
                Padding = new Thickness(10, 3, 10, 3), Margin = new Thickness(0, 0, 0, 8), HorizontalAlignment = HorizontalAlignment.Left, Child = _draftTarget
            });
            _draftHint = new TextBlock { FontSize = 12, FontWeight = FontWeights.Medium, Foreground = GlassTheme.AccentAmber, TextWrapping = TextWrapping.Wrap };
            _draftPanel.Children.Add(new Border {
                Background = GlassTheme.BgWarn, BorderBrush = GlassTheme.BorderWarn, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(8),
                Padding = new Thickness(10, 6, 10, 6), Margin = new Thickness(0, 0, 0, 8), Child = _draftHint
            });
            _draftBox = new TextBox {
                FontFamily = GlassTheme.UiFont, FontSize = 13.5, FontWeight = FontWeights.Medium, Foreground = GlassTheme.TextPrimary,
                Background = Brushes.Transparent, BorderThickness = new Thickness(0), MinHeight = 36, MaxHeight = 150, TextWrapping = TextWrapping.Wrap,
                AcceptsReturn = true, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, FocusVisualStyle = null
            };
            _draftBox.PreviewMouseLeftButtonDown += (s, e) => {
                SetNoActivateMode(false);
                _focusWasActivated = true;
                Activate();
            };
            _draftBox.TextChanged += (s, e) => ScheduleDraftSync();
            _draftPanel.Children.Add(new Border {
                Background = GlassTheme.BgCard, BorderBrush = GlassTheme.BorderHairline, BorderThickness = new Thickness(1), CornerRadius = new CornerRadius(10),
                Padding = new Thickness(10, 8, 10, 8), Margin = new Thickness(0, 0, 0, 9), Child = _draftBox
            });

            _draftSendBtn = GlassTheme.CreatePrimaryPill("确认发送", 28, 12.5, 68);
            _draftSendBtn.Click += (s, e) => RunDraftAction("send");
            _draftFillBtn = GlassTheme.CreateSecondaryPill("仅填入", 28, 12, 56);
            _draftFillBtn.Click += (s, e) => RunDraftAction("fill");
            var more = GlassTheme.CreateSecondaryPill("继续说", 28, 12, 56);
            more.Click += (s, e) => ContinueDraft(_draftBox, _draftCaptionBar);
            var redo = GlassTheme.CreateSecondaryPill("重说", 28, 12, 46);
            redo.Click += (s, e) => RunDraftAction("redo");
            var close = GlassTheme.CreateSecondaryPill("关闭", 28, 12, 46);
            close.Click += (s, e) => OnCloseClicked("btn_close_wechat_draft");
            var row = new StackPanel { Orientation = Orientation.Horizontal, HorizontalAlignment = HorizontalAlignment.Right };
            foreach (var b in new[] { _draftSendBtn, more, _draftFillBtn, redo, close }) {
                b.Margin = new Thickness(5, 0, 0, 0);
                row.Children.Add(b);
            }
            _draftPanel.Children.Add(row);
            _draftCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("说「确认发送 / 继续说 / 填入 / 重说 / 关闭」或点击");
            _draftPanel.Children.Add(_draftCaptionBar.Root);
            _contentStack.Children.Add(_draftPanel);
        }

        private const string CoreGone = "小冰后台没有连上，没有发送，请过几秒再试";

        /// <summary>「继续说」 on any card with a text: what stands in the box now is kept, and more is dictated behind it.</summary>
        private void ContinueDraft(TextBox box, VoiceCaptionBar caption) {
            if (_ipc == null) return;
            _draftSyncTimer.Stop();
            if (!_ipc.SendDraftAction("continue", box.Text ?? "", _current.Epoch)) BubbleUiHelpers.SetCaptionBarDefault(caption, CoreGone);
        }

        /// <summary>The text that waits for more, shown above the new words.</summary>
        private static Border BuildTextBefore(out TextBlock text) {
            text = new TextBlock {
                FontSize = 12, Foreground = GlassTheme.TextSecondary, TextWrapping = TextWrapping.Wrap, TextTrimming = TextTrimming.CharacterEllipsis, MaxHeight = 66
            };
            return new Border {
                Background = GlassTheme.BgBadgeBlue, CornerRadius = new CornerRadius(8), Padding = new Thickness(9, 5, 9, 5),
                Margin = new Thickness(0, 7, 0, 0), Visibility = Visibility.Collapsed, Child = text
            };
        }

        private void RenderTextBefore(StateDto st) {
            bool any = !string.IsNullOrEmpty(st.TextBefore);
            _listenBefore.Text = _nyCustomBefore.Text = any ? "已保留原文：" + st.TextBefore : "";
            Show(_listenBeforeBox, any);
            Show(_nyCustomBeforeBox, any);
        }

        private void RunDraftAction(string action) {
            if (_current.State != "preview_wechat_draft" || _ipc == null) return;
            _draftSyncTimer.Stop();
            if (action != "redo" && string.IsNullOrWhiteSpace(_draftBox.Text)) {
                BubbleUiHelpers.SetCaptionBarDefault(_draftCaptionBar, "正文为空，请先输入内容或点击「重说」");
                return;
            }
            if (!_ipc.SendDraftAction(action, _draftBox.Text ?? "", _current.Epoch)) BubbleUiHelpers.SetCaptionBarDefault(_draftCaptionBar, CoreGone);
        }

        private void RenderDraftCard(StateDto st) {
            _stabilizeTimer.Stop();
            _waitingForStableText = false;
            if (_weType != null) _weType.ReleaseHold("enter_wechat_draft");
            _draftPanel.Visibility = Visibility.Visible;
            _draftTarget.Text = "微信 · " + st.WechatRecipient;
            _draftHint.Text = string.IsNullOrWhiteSpace(st.StatusHint) ? DraftHint : st.StatusHint;
            string text = st.PendingPrompt ?? "";
            if (_draftBox.Text != text && !_draftBox.IsKeyboardFocused) {
                _suppressDraftSync = true;
                _draftBox.Text = text;
                _suppressDraftSync = false;
            }
            BubbleUiHelpers.SetCaptionBarDefault(_draftCaptionBar, "说「确认发送 / 继续说 / 填入 / 重说 / 关闭」或点击");
        }

        /// <summary>Who or what the dictated text is for, when it is not a bot.</summary>
        private void RenderDictationTarget(StateDto st) {
            if (st.DictationFor == "wechat") {
                _listenBotName.Text = "发给：微信 · " + st.WechatRecipient;
                _listenBotLoc.Text = st.TextBefore.Length > 0 ? "" : "说完先核对，不会直接发出";
            } else if (st.DictationFor == "search") {
                _listenBotName.Text = "语音搜索";
                _listenBotLoc.Text = "";
            }
        }

        private void RenderChoices(StateDto st) {
            _choiceStack.Children.Clear();
            for (int i = 0; i < st.Choices.Count; i++) {
                _choiceStack.Children.Add(BubbleUiHelpers.BuildChoiceRow(i + 1, st.Choices[i], "", false,
                    n => { if (_ipc != null) _ipc.SendAppBarAction("pick:" + n); }));
            }
            Show(_choiceStack, st.Choices.Count > 0);
            if (st.Choices.Count > 0 && !string.IsNullOrWhiteSpace(st.StatusHint)) {
                BubbleUiHelpers.SetCaptionBarDefault(_readingCaptionBar, st.StatusHint);
            }
        }

        /// <summary>Numbers stay only while a bar is open or an action on that window is running.</summary>
        internal static bool KeepsNumbers(string state) { return IsAppBar(state) || state == "switching_app"; }

        internal void HandleRunPlan(PlanDto plan) {
            if (plan == null) return;
            _prevForeground = IntPtr.Zero;
            _focusWasActivated = false;
            var shown = VisualNumberOverlay.Current;
            Func<bool> cancelled = () => {
                var c = _current;
                return c != null && (c.Epoch > plan.Epoch || c.Epoch == plan.Epoch && c.State == "standby");
            };
            NumbersWait();
            ThreadPool.QueueUserWorkItem(_ => {
                var outcome = DesktopPlanRunner.Run(plan, shown, cancelled);
                Dispatcher.BeginInvoke(new Action(() => {
                    ShowNumbers(cancelled() ? null : outcome.Numbers);
                    foreach (var s in plan.Steps) {
                        if (s.Tool == "hide_numbers") _numbersOff = true;
                        if (s.Tool == "show_numbers") _numbersOff = false;
                    }
                    NumbersDone();
                    if (_ipc != null) _ipc.SendDesktopResult(plan.Epoch, "run_plan", outcome.Result, "", outcome.App);
                }));
            });
        }

        private static void ShowNumbers(NumberLayer layer) {
            if (layer == null) VisualNumberOverlay.Clear();
            else if (layer != VisualNumberOverlay.Current) VisualNumberOverlay.Show(layer);
        }

        internal void HandleCompose(ComposeDto dto) {
            if (dto == null) return;
            _prevForeground = IntPtr.Zero;
            _focusWasActivated = false;
            _composing = true;
            VisualNumberOverlay.Clear();
            // The card must not lie over the input box or the send button.
            PositionBubble();
            Func<bool> cancelled = () => {
                var c = _current;
                return c != null && (c.Epoch > dto.Epoch || c.Epoch == dto.Epoch && c.State != "switching_app");
            };
            ThreadPool.QueueUserWorkItem(_ => {
                string title;
                var r = WeChatComposeBridge.Run(dto, cancelled, out title);
                if (_ipc != null) _ipc.SendDesktopResult(dto.Epoch, "wechat_compose", r, title, "wechat");
            });
        }

        internal void HandleSwitchOrcaBotInplace(SwitchOrcaBotInplaceDto dto) {
            if (dto == null) return;
            string botName = dto.BotName ?? "";
            RunOnOrca(dto.Epoch, botName, () => OrcaMainWindowBridge.SwitchBotInPlace(botName));
        }

        internal void HandleScrollOrcaChat(ScrollOrcaChatDto dto) {
            if (dto == null) return;
            string dir = dto.Direction ?? "down";
            RunOnOrca(dto.Epoch, "", () => OrcaMainWindowBridge.ScrollChatPage(dir));
        }

        private void RunOnOrca(ulong epoch, string botName, Func<OrcaBridgeResult> run) {
            _prevForeground = IntPtr.Zero;
            _focusWasActivated = false;
            ThreadPool.QueueUserWorkItem(_ => {
                var r = run();
                if (_ipc != null) _ipc.SendOrcaActionResult(epoch, r.Action, r.Ok, r.Status, botName, r.Detail);
            });
        }
    }
}
