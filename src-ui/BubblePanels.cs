using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;
using System.Windows.Shapes;

namespace OrcaVoiceV5 {
    /// <summary>
    /// Modular UI panel builder partial for BubbleWindow (Listening, Processing, PreviewConfirm, ChoosingBot, Toast, CommandPalette).
    /// Keeps every .cs file cleanly under 1200 lines!
    /// </summary>
    internal sealed partial class BubbleWindow {
        private void BuildCorePanels() {
            // === 1. LISTENING PANEL ===
            _listeningPanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };

            _listenBotRow = new Grid { Margin = new Thickness(0, 0, 0, 9), Visibility = Visibility.Visible };
            _listenBotRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            _listenBotRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            _listenBotRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var listenLeft = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            _listenBotBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(9, 2.5, 9, 2.5),
                VerticalAlignment = VerticalAlignment.Center
            };
            _listenBotName = new TextBlock {
                Text = "发给：主助理",
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue
            };
            _listenBotBadge.Child = _listenBotName;
            listenLeft.Children.Add(_listenBotBadge);

            _listenBotLoc = new TextBlock {
                Text = "本机",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(6, 0, 0, 0)
            };
            listenLeft.Children.Add(_listenBotLoc);
            Grid.SetColumn(listenLeft, 0);
            _listenBotRow.Children.Add(listenLeft);

            _listenWetypePill = new Border {
                Background = GlassTheme.BgBadgeBlue,
                BorderBrush = new SolidColorBrush(Color.FromArgb(0x44, 0x00, 0x71, 0xE3)),
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(8, 2, 8, 2),
                VerticalAlignment = VerticalAlignment.Center
            };
            _listenWetypePillText = new TextBlock {
                Text = "正在启动语音...",
                FontSize = 11,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue
            };
            _listenWetypePill.Child = _listenWetypePillText;
            Grid.SetColumn(_listenWetypePill, 2);
            _listenBotRow.Children.Add(_listenWetypePill);
            _listeningPanel.Children.Add(_listenBotRow);

            var topListen = new Grid();
            topListen.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            topListen.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            topListen.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var waveHost = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                Height = 28,
                Margin = new Thickness(0, 0, 11, 0)
            };
            for (int i = 0; i < 7; i++) {
                var bar = new Border {
                    Width = 3.5,
                    Height = 6,
                    CornerRadius = new CornerRadius(2),
                    Background = GlassTheme.WaveGradient,
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(i == 0 ? 0 : 2.5, 0, 0, 0)
                };
                _waveBars[i] = bar;
                waveHost.Children.Add(bar);
            }
            Grid.SetColumn(waveHost, 0);
            topListen.Children.Add(waveHost);

            var dictBoxHost = new Grid { VerticalAlignment = VerticalAlignment.Center };
            _dictationTextBox = new TextBox {
                FontFamily = GlassTheme.UiFont,
                FontSize = 14,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                Padding = new Thickness(0, 2, 0, 2),
                TextWrapping = TextWrapping.Wrap,
                MaxHeight = 84,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                AcceptsReturn = false,
                FocusVisualStyle = null
            };
            _dictationPlaceholder = new TextBlock {
                Text = "请直接说话（说完停顿 1.8 秒自动整理）",
                FontFamily = GlassTheme.UiFont,
                FontSize = 13,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextTertiary,
                TextWrapping = TextWrapping.Wrap,
                VerticalAlignment = VerticalAlignment.Center,
                IsHitTestVisible = false
            };
            _dictationTextBox.TextChanged += OnDictationTextChanged;
            _dictationTextBox.PreviewKeyDown += (s, e) => {
                if (e.Key == Key.Escape) {
                    e.Handled = true;
                    OnCloseClicked("esc_in_listening");
                } else if (e.Key == Key.Enter) {
                    e.Handled = true;
                    TriggerManualFinishListening();
                }
            };
            dictBoxHost.Children.Add(_dictationTextBox);
            dictBoxHost.Children.Add(_dictationPlaceholder);
            Grid.SetColumn(dictBoxHost, 1);
            topListen.Children.Add(dictBoxHost);

            var listenBtns = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(10, 0, 0, 0)
            };
            var btnFinish = GlassTheme.CreatePrimaryPill("完成", 28, 12.5, 50);
            btnFinish.Click += (s, e) => TriggerManualFinishListening();
            var btnListenClose = GlassTheme.CreateSecondaryPill("关闭", 28, 12.5, 50);
            btnListenClose.Margin = new Thickness(6, 0, 0, 0);
            btnListenClose.Click += (s, e) => OnCloseClicked("btn_close_listening");
            listenBtns.Children.Add(btnFinish);
            listenBtns.Children.Add(btnListenClose);
            Grid.SetColumn(listenBtns, 2);
            topListen.Children.Add(listenBtns);

            _listeningPanel.Children.Add(topListen);

            _listenHintBlock = new TextBlock {
                Text = "正在检测语音通道，请稍候或直接开口...",
                FontSize = 11.5,
                Foreground = GlassTheme.TextTertiary,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(0, 7, 0, 0)
            };
            _listenBeforeBox = BuildTextBefore(out _listenBefore);
            _listeningPanel.Children.Add(_listenBeforeBox);
            _listeningPanel.Children.Add(_listenHintBlock);
            _contentStack.Children.Add(_listeningPanel);

            // === 2. PROCESSING / SENDING PANEL ===
            _processingPanel = new Grid { Visibility = Visibility.Collapsed };
            _processingPanel.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            _processingPanel.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            _processingPanel.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            var dotsPanel = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                Height = 24,
                Margin = new Thickness(2, 0, 12, 0)
            };
            for (int i = 0; i < 3; i++) {
                var dot = new Ellipse {
                    Width = 6.5,
                    Height = 6.5,
                    Fill = GlassTheme.Blue,
                    Margin = new Thickness(i == 0 ? 0 : 5, 0, 0, 0),
                    VerticalAlignment = VerticalAlignment.Center,
                    RenderTransform = new TranslateTransform(0, 0)
                };
                _dots[i] = dot;
                dotsPanel.Children.Add(dot);
            }
            Grid.SetColumn(dotsPanel, 0);
            _processingPanel.Children.Add(dotsPanel);

            _procLabel = new TextBlock {
                Text = "正在理解指令...",
                FontSize = 14,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(_procLabel, 1);
            _processingPanel.Children.Add(_procLabel);

            _procCloseBtn = GlassTheme.CreateSecondaryPill("取消", 28, 12.5, 50);
            _procCloseBtn.Click += (s, e) => OnCloseClicked("btn_cancel_busy");
            Grid.SetColumn(_procCloseBtn, 2);
            _processingPanel.Children.Add(_procCloseBtn);
            _contentStack.Children.Add(_processingPanel);

            // === 3. PREVIEW CONFIRM PANEL ===
            _previewCardBorder = new Border {
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                CornerRadius = new CornerRadius(10),
                Visibility = Visibility.Collapsed
            };
            var prevStack = new StackPanel { Orientation = Orientation.Vertical };

            var targetRow = new Grid { Margin = new Thickness(0, 0, 0, 8) };
            targetRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            targetRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            _previewBotBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(10, 3, 10, 3),
                VerticalAlignment = VerticalAlignment.Center
            };
            _previewBotNameBlock = new TextBlock {
                Text = "主助理",
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue
            };
            _previewBotBadge.Child = _previewBotNameBlock;
            Grid.SetColumn(_previewBotBadge, 0);
            targetRow.Children.Add(_previewBotBadge);

            _previewBotLocBlock = new TextBlock {
                Text = "本机",
                FontSize = 11.5,
                Foreground = GlassTheme.TextTertiary,
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Right
            };
            Grid.SetColumn(_previewBotLocBlock, 1);
            targetRow.Children.Add(_previewBotLocBlock);
            prevStack.Children.Add(targetRow);

            _previewWarnBanner = new Border {
                Background = GlassTheme.BgWarn,
                BorderBrush = GlassTheme.BorderWarn,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(8),
                Padding = new Thickness(10, 6, 10, 6),
                Margin = new Thickness(0, 0, 0, 8),
                Visibility = Visibility.Collapsed
            };
            _previewWarnText = new TextBlock {
                Text = "生产环境 · 需确认后发出",
                FontSize = 12,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.AccentAmber,
                TextWrapping = TextWrapping.Wrap
            };
            _previewWarnBanner.Child = _previewWarnText;
            prevStack.Children.Add(_previewWarnBanner);

            var editBorder = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(10, 8, 10, 8),
                Margin = new Thickness(0, 0, 0, 9)
            };
            _previewEditBox = new TextBox {
                FontFamily = GlassTheme.UiFont,
                FontSize = 13.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                Background = Brushes.Transparent,
                BorderThickness = new Thickness(0),
                MinHeight = 36,
                MaxHeight = 104,
                TextWrapping = TextWrapping.Wrap,
                AcceptsReturn = true,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                FocusVisualStyle = null
            };
            _previewEditBox.PreviewMouseLeftButtonDown += (s, e) => {
                SetNoActivateMode(false);
                _focusWasActivated = true;
                Activate();
            };
            _previewEditBox.TextChanged += (s, e) => ScheduleDraftSync();
            _previewEditBox.PreviewKeyDown += (s, e) => {
                if (e.Key == Key.Escape) {
                    e.Handled = true;
                    OnCloseClicked("esc_in_preview");
                } else if (e.Key == Key.Enter && (Keyboard.Modifiers & ModifierKeys.Shift) == 0) {
                    e.Handled = true;
                    TriggerConfirmSend();
                }
            };
            editBorder.Child = _previewEditBox;
            prevStack.Children.Add(editBorder);

            var prevBtnRow = new StackPanel {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Right
            };
            _previewSendBtn = GlassTheme.CreatePrimaryPill("确认发送", 28, 12.5, 68);
            _previewSendBtn.Click += (s, e) => TriggerConfirmSend();

            _previewSendAmberBtn = GlassTheme.CreateAmberPill("确认发送", 28, 12, 72);
            _previewSendAmberBtn.Visibility = Visibility.Collapsed;
            _previewSendAmberBtn.Click += (s, e) => TriggerConfirmSend();

            var btnOpenWin = GlassTheme.CreateSecondaryPill("打开窗口", 28, 12, 64);
            btnOpenWin.Margin = new Thickness(5, 0, 0, 0);
            btnOpenWin.Click += (s, e) => { if (_ipc != null) _ipc.SendOpenActiveBotWindow(); };

            var btnChangeBot = GlassTheme.CreateSecondaryPill("换机器人", 28, 12, 64);
            btnChangeBot.Margin = new Thickness(5, 0, 0, 0);
            btnChangeBot.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("change_bot"); };

            var btnContinue = GlassTheme.CreateSecondaryPill("继续说", 28, 12, 52);
            btnContinue.Margin = new Thickness(5, 0, 0, 0);
            btnContinue.Click += (s, e) => ContinueDraft(_previewEditBox, _previewCaptionBar);

            var btnRetry = GlassTheme.CreateSecondaryPill("重说", 28, 12, 46);
            btnRetry.Margin = new Thickness(5, 0, 0, 0);
            btnRetry.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("retry_speak"); };

            var btnPrevClose = GlassTheme.CreateSecondaryPill("关闭", 28, 12, 46);
            btnPrevClose.Margin = new Thickness(5, 0, 0, 0);
            btnPrevClose.Click += (s, e) => OnCloseClicked("btn_close_preview");

            prevBtnRow.Children.Add(_previewSendBtn);
            prevBtnRow.Children.Add(_previewSendAmberBtn);
            prevBtnRow.Children.Add(btnContinue);
            prevBtnRow.Children.Add(btnOpenWin);
            prevBtnRow.Children.Add(btnChangeBot);
            prevBtnRow.Children.Add(btnRetry);
            prevBtnRow.Children.Add(btnPrevClose);
            prevStack.Children.Add(prevBtnRow);

            _previewCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("请说「确认发送 / 继续说 / 重说 / 换机器人 / 关闭」或点击");
            prevStack.Children.Add(_previewCaptionBar.Root);

            _previewCardBorder.Child = prevStack;
            _contentStack.Children.Add(_previewCardBorder);

            // === 4. CHOOSING BOT PANEL ===
            _choosingPanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };

            _choosingRetryBanner = new Border {
                Background = GlassTheme.BgWarn,
                BorderBrush = GlassTheme.BorderWarn,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(11, 8, 11, 8),
                Margin = new Thickness(0, 0, 0, 10),
                Visibility = Visibility.Collapsed
            };
            _choosingRetryText = new TextBlock {
                Text = "未录到内容，说「重说」再次开启语音，或直接重新选择机器人",
                FontSize = 12.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.AccentAmber,
                TextWrapping = TextWrapping.Wrap
            };
            _choosingRetryBanner.Child = _choosingRetryText;
            _choosingPanel.Children.Add(_choosingRetryBanner);

            _choosingPendingCard = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(11, 8, 11, 8),
                Margin = new Thickness(0, 0, 0, 10)
            };
            var pendingInner = new StackPanel { Orientation = Orientation.Vertical };
            pendingInner.Children.Add(new TextBlock {
                Text = "待发内容",
                FontSize = 11,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextTertiary,
                Margin = new Thickness(0, 0, 0, 3)
            });
            _choosingPendingBlock = new TextBlock {
                Text = "",
                FontSize = 13.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                TextWrapping = TextWrapping.Wrap,
                MaxHeight = 64,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            pendingInner.Children.Add(_choosingPendingBlock);
            _choosingPendingCard.Child = pendingInner;
            _choosingPanel.Children.Add(_choosingPendingCard);

            _choosingHeaderBlock = new TextBlock {
                Text = "选择发送对象",
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextSecondary,
                Margin = new Thickness(2, 0, 0, 6)
            };
            _choosingPanel.Children.Add(_choosingHeaderBlock);

            _botRowsStack = new StackPanel { Orientation = Orientation.Vertical };
            _choosingPanel.Children.Add(_botRowsStack);

            var chooseFooter = new Grid { Margin = new Thickness(0, 10, 0, 0) };
            chooseFooter.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            chooseFooter.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _chooseCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("直接说「第一~第六 / 机器人名 / 重说 / 关闭」或点击");
            _chooseCaptionBar.Root.Margin = new Thickness(0, 0, 8, 0);
            Grid.SetColumn(_chooseCaptionBar.Root, 0);
            chooseFooter.Children.Add(_chooseCaptionBar.Root);

            var chooseRightBtns = new StackPanel { Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center };
            _chooseRetryBtn = GlassTheme.CreatePrimaryPill("重说", 28, 12.5, 50);
            _chooseRetryBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("retry_speak"); };
            var chooseClose = GlassTheme.CreateSecondaryPill("关闭", 28, 12.5, 50);
            chooseClose.Margin = new Thickness(6, 0, 0, 0);
            chooseClose.Click += (s, e) => OnCloseClicked("btn_close_choosing");
            chooseRightBtns.Children.Add(_chooseRetryBtn);
            chooseRightBtns.Children.Add(chooseClose);
            Grid.SetColumn(chooseRightBtns, 1);
            chooseFooter.Children.Add(chooseRightBtns);
            _choosingPanel.Children.Add(chooseFooter);

            _contentStack.Children.Add(_choosingPanel);

            // === 5. TOAST PANEL ===
            _toastPanel = new Grid { Visibility = Visibility.Collapsed };
            _toastPanel.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            _toastPanel.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            _toastLabel = new TextBlock {
                Text = "已完成",
                FontSize = 13.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.AccentGreen,
                HorizontalAlignment = HorizontalAlignment.Center,
                VerticalAlignment = VerticalAlignment.Center,
                TextWrapping = TextWrapping.Wrap
            };
            Grid.SetColumn(_toastLabel, 0);
            _toastPanel.Children.Add(_toastLabel);

            _toastOpenBtn = GlassTheme.CreateSecondaryPill("打开窗口", 26, 12, 66);
            _toastOpenBtn.Margin = new Thickness(10, 0, 0, 0);
            _toastOpenBtn.Visibility = Visibility.Collapsed;
            _toastOpenBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendOpenActiveBotWindow(); };
            Grid.SetColumn(_toastOpenBtn, 1);
            _toastPanel.Children.Add(_toastOpenBtn);
            _contentStack.Children.Add(_toastPanel);
        }

        private void BuildCommandPalettePanel() {
            // === 8. STAGE-1 COMMAND PALETTE PANEL ===
            _commandPalettePanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };

            var palHeader = new Grid { Margin = new Thickness(0, 0, 0, 10) };
            palHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            palHeader.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _palTitle = new TextBlock {
                Text = "小冰小冰 · 请直接说要做什么",
                FontSize = 14.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(_palTitle, 0);
            palHeader.Children.Add(_palTitle);

            var palHeaderBtns = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center
            };
            var palSwitch = GlassTheme.CreateSecondaryPill("切机器人", 26, 12, 64);
            palSwitch.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("enter_switch_bot_picker"); };
            var palClose = GlassTheme.CreateSecondaryPill("关闭", 26, 12, 48);
            palClose.Margin = new Thickness(6, 0, 0, 0);
            palClose.Click += (s, e) => OnCloseClicked("btn_close_palette");
            palHeaderBtns.Children.Add(palSwitch);
            palHeaderBtns.Children.Add(palClose);
            Grid.SetColumn(palHeaderBtns, 1);
            palHeader.Children.Add(palHeaderBtns);
            _commandPalettePanel.Children.Add(palHeader);

            var pinZeroBtn = BubbleUiHelpers.BuildPaletteZeroRow(() => {
                UiLogger.Info("UI", "Palette row 0 (Needs-You) clicked");
                if (_ipc != null) _ipc.SendCommand("check_needs_you");
            });
            _paletteButtons[0] = pinZeroBtn;
            _commandPalettePanel.Children.Add(pinZeroBtn);

            _commandPalettePanel.Children.Add(new TextBlock {
                Text = "选择机器人开始语音对话",
                FontSize = 11.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextTertiary,
                Margin = new Thickness(2, 9, 0, 5)
            });

            _paletteBotsStack = new StackPanel { Orientation = Orientation.Vertical };
            _commandPalettePanel.Children.Add(_paletteBotsStack);

            _palCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("说「需要我的 / 第一个~第六个 / 上 / 下 / 切机器人 / 关闭」");
            _palCaptionBar.Root.Margin = new Thickness(0, 9, 0, 0);
            _commandPalettePanel.Children.Add(_palCaptionBar.Root);
            _contentStack.Children.Add(_commandPalettePanel);
        }
    }
}
