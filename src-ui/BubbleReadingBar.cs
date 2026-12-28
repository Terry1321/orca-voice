using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.1.2 Compact no-activate bottom-right Reading Bar (`VoiceState::ReadingOrcaChat`):
    /// - Strictly `WS_EX_NOACTIVATE` (never steals Orca focus or blocks chat messages / bottom input).
    /// - Shows `正在看：<bot>` (or `Orca 页面滚动`), 5-bar micro-waveform, live caption receipt,
    ///   and 6 icon-free text-only pills (`上页`, `下页`, `到底`, `切机器人`, `说话`, `关闭`).
    /// </summary>
    internal sealed partial class BubbleWindow {
        private StackPanel _readingPanel;
        private Border _readingBotBadge;
        private TextBlock _readingBotTitle;
        private Button _barPrevTabBtn, _barNextTabBtn, _barInputBtn, _barNumbersBtn, _barListUpBtn, _barListDownBtn;
        private Button _readingUpBtn;
        private Button _readingDownBtn;
        private Button _readingBottomBtn;
        private Button _readingSwitchBtn;
        private Button _readingSpeakBtn;
        private Button _readingCloseBtn;
        private VoiceCaptionBar _readingCaptionBar;

        private void BuildReadingOrcaPanel() {
            _readingPanel = new StackPanel {
                Orientation = Orientation.Vertical,
                Visibility = Visibility.Collapsed
            };

            var topRow = new Grid();
            topRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            topRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _readingBotBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(9, 3, 9, 3),
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Left
            };
            _readingBotTitle = new TextBlock {
                Text = "Orca 页面滚动",
                FontSize = 12,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.Blue,
                TextTrimming = TextTrimming.CharacterEllipsis
            };
            _readingBotBadge.Child = _readingBotTitle;
            Grid.SetColumn(_readingBotBadge, 0);
            topRow.Children.Add(_readingBotBadge);

            var btnRow = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center,
                Margin = new Thickness(6, 0, 0, 0)
            };

            _barPrevTabBtn = CreateBarPill("上个标签", 60, "prev");
            _barNextTabBtn = CreateBarPill("下个标签", 60, "next");
            _barNextTabBtn.Margin = new Thickness(4, 0, 4, 0);
            _barInputBtn = CreateBarPill("输入框", 50, "focus");
            _barNumbersBtn = CreateBarPill("标号", 40, "numbers");
            _barListUpBtn = CreateBarPill("列表上", 50, "list_up");
            _barListDownBtn = CreateBarPill("列表下", 50, "list_down");
            _barListDownBtn.Margin = new Thickness(4, 0, 4, 0);

            _readingUpBtn = GlassTheme.CreateSecondaryPill("上页", 25, 11.5, 40);
            _readingUpBtn.Click += (s, e) => ScrollFromBar("up");

            _readingDownBtn = GlassTheme.CreateSecondaryPill("下页", 25, 11.5, 40);
            _readingDownBtn.Margin = new Thickness(4, 0, 0, 0);
            _readingDownBtn.Click += (s, e) => ScrollFromBar("down");

            _readingBottomBtn = GlassTheme.CreateSecondaryPill("到底", 25, 11.5, 40);
            _readingBottomBtn.Margin = new Thickness(4, 0, 0, 0);
            _readingBottomBtn.Click += (s, e) => ScrollFromBar("bottom");

            _readingSwitchBtn = GlassTheme.CreateSecondaryPill("切机器人", 25, 11.5, 60);
            _readingSwitchBtn.Margin = new Thickness(4, 0, 0, 0);
            _readingSwitchBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("enter_switch_bot_picker"); };

            _readingSpeakBtn = GlassTheme.CreatePrimaryPill("说话", 25, 11.5, 42);
            _readingSpeakBtn.Margin = new Thickness(4, 0, 0, 0);
            _readingSpeakBtn.Click += (s, e) => {
                if (_ipc == null) return;
                if (IsAppBar(_current.State)) _ipc.SendAppBarAction("speak");
                else _ipc.SendCommand("reading_start_speak");
            };

            _readingCloseBtn = GlassTheme.CreateSecondaryPill("关闭", 25, 11.5, 40);
            _readingCloseBtn.Margin = new Thickness(4, 0, 0, 0);
            _readingCloseBtn.Click += (s, e) => OnCloseClicked("btn_close_reading");

            btnRow.Children.Add(_barNumbersBtn);
            btnRow.Children.Add(_barListUpBtn);
            btnRow.Children.Add(_barListDownBtn);
            btnRow.Children.Add(_barPrevTabBtn);
            btnRow.Children.Add(_barNextTabBtn);
            btnRow.Children.Add(_readingUpBtn);
            btnRow.Children.Add(_readingDownBtn);
            btnRow.Children.Add(_readingBottomBtn);
            btnRow.Children.Add(_barInputBtn);
            btnRow.Children.Add(_readingSwitchBtn);
            btnRow.Children.Add(_readingSpeakBtn);
            btnRow.Children.Add(_readingCloseBtn);
            Grid.SetColumn(btnRow, 1);
            topRow.Children.Add(btnRow);

            _readingPanel.Children.Add(topRow);
            _choiceStack = new StackPanel { Margin = new Thickness(0, 8, 0, 0), Visibility = Visibility.Collapsed };
            _readingPanel.Children.Add(_choiceStack);

            _readingCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("说「上 / 下 / 到底部 / 切机器人 / 说话 / 关闭」或点击");
            _readingCaptionBar.Root.Margin = new Thickness(0, 7, 0, 0);
            if (_readingCaptionBar.Bars.Length >= 7) {
                _readingCaptionBar.Bars[5].Visibility = Visibility.Collapsed;
                _readingCaptionBar.Bars[6].Visibility = Visibility.Collapsed;
            }
            _readingPanel.Children.Add(_readingCaptionBar.Root);

            _contentStack.Children.Add(_readingPanel);
        }

        private Button CreateBarPill(string text, double minWidth, string action) {
            var pill = GlassTheme.CreateSecondaryPill(text, 25, 11.5, minWidth);
            pill.Margin = new Thickness(4, 0, 0, 0);
            pill.Click += (s, e) => { if (_ipc != null) _ipc.SendAppBarAction(action); };
            return pill;
        }

        private void ScrollFromBar(string direction) {
            if (_ipc == null) return;
            if (_current != null && IsAppBar(_current.State)) _ipc.SendAppBarAction(direction);
            else _ipc.SendScrollOrcaPage(direction);
        }

        private static void Show(UIElement e, bool visible) { e.Visibility = visible ? Visibility.Visible : Visibility.Collapsed; }

        private void RenderReadingOrcaBar(StateDto st) {
            bool wechat = st != null && st.State == "reading_wechat", browser = st != null && st.State == "reading_browser";
            bool bar = st != null && IsAppBar(st.State);
            Show(_barNumbersBtn, bar);
            Show(_barListUpBtn, wechat);
            Show(_barListDownBtn, wechat);
            Show(_barPrevTabBtn, browser);
            Show(_barNextTabBtn, browser);
            Show(_barInputBtn, wechat);
            Show(_readingSwitchBtn, !bar);
            Show(_readingSpeakBtn, !bar || wechat || browser);
            _readingSpeakBtn.Content = browser ? "语音搜索" : "说话";
            Show(_choiceStack, false);
            if (bar) {
                _readingBotBadge.Background = GlassTheme.BgBadgeBlue;
                _readingBotTitle.Foreground = GlassTheme.Blue;
                _readingBotTitle.Text = wechat ? "微信" : browser ? "浏览器" : "当前软件";
                BubbleUiHelpers.SetCaptionBarDefault(_readingCaptionBar, wechat
                    ? "说「第三个 / 列表下翻 / 上 / 下 / 帮我回… / 返回主页 / 关闭」"
                    : browser ? "说「第三个 / 关闭第三个 / 恢复标签 / 网页标号 / 搜索… / 关闭」"
                    : "说「显示编号 / 第三个 / 下一个文档 / 下一个表 / 全屏 / 关闭」");
                RenderChoices(st);
                return;
            }
            if (st != null && st.ReadingBot != null && !string.IsNullOrWhiteSpace(st.ReadingBot.Name)) {
                bool hr = st.ReadingBot.HighRisk;
                _readingBotBadge.Background = hr ? GlassTheme.BgWarn : GlassTheme.BgBadgeBlue;
                _readingBotTitle.Foreground = hr ? GlassTheme.AccentAmber : GlassTheme.Blue;
                _readingBotTitle.Text = "正在看：" + st.ReadingBot.Name;
                BubbleUiHelpers.SetCaptionBarDefault(
                    _readingCaptionBar,
                    "说「上 / 下 / 到底部 / 切机器人 / 说话 / 关闭」或点击");
            } else {
                _readingBotBadge.Background = GlassTheme.BgBadgeBlue;
                _readingBotTitle.Foreground = GlassTheme.Blue;
                _readingBotTitle.Text = "Orca 页面滚动";
                BubbleUiHelpers.SetCaptionBarDefault(
                    _readingCaptionBar,
                    "说「上 / 下 / 到底部 / 切机器人 / 关闭」或点击");
            }
        }
    }
}
