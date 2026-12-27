using System;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.1.1 Compact no-activate bottom-right Reading Bar (`VoiceState::ReadingOrcaChat`):
    /// - Strictly `WS_EX_NOACTIVATE` (never steals Orca focus or blocks chat messages / bottom input).
    /// - Shows `正在看：<bot>` (or `Orca 页面滚动`), 5-bar micro-waveform, live caption receipt,
    ///   and 4 icon-free text-only capsules (`上页`, `下页`, `说话`, `关闭`).
    /// </summary>
    internal sealed partial class BubbleWindow {
        private StackPanel _readingPanel;
        private Border _readingBotBadge;
        private TextBlock _readingBotTitle;
        private Button _readingUpBtn;
        private Button _readingDownBtn;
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
                Padding = new Thickness(10, 3, 10, 3),
                VerticalAlignment = VerticalAlignment.Center,
                HorizontalAlignment = HorizontalAlignment.Left
            };
            _readingBotTitle = new TextBlock {
                Text = "Orca 页面滚动",
                FontSize = 12.5,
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
                Margin = new Thickness(8, 0, 0, 0)
            };

            _readingUpBtn = GlassTheme.CreateSecondaryPill("上页", 26, 12, 44);
            _readingUpBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendScrollOrcaPage("up"); };

            _readingDownBtn = GlassTheme.CreateSecondaryPill("下页", 26, 12, 44);
            _readingDownBtn.Margin = new Thickness(5, 0, 0, 0);
            _readingDownBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendScrollOrcaPage("down"); };

            _readingSpeakBtn = GlassTheme.CreatePrimaryPill("说话", 26, 12, 46);
            _readingSpeakBtn.Margin = new Thickness(5, 0, 0, 0);
            _readingSpeakBtn.Click += (s, e) => { if (_ipc != null) _ipc.SendCommand("reading_start_speak"); };

            _readingCloseBtn = GlassTheme.CreateSecondaryPill("关闭", 26, 12, 44);
            _readingCloseBtn.Margin = new Thickness(5, 0, 0, 0);
            _readingCloseBtn.Click += (s, e) => OnCloseClicked("btn_close_reading");

            btnRow.Children.Add(_readingUpBtn);
            btnRow.Children.Add(_readingDownBtn);
            btnRow.Children.Add(_readingSpeakBtn);
            btnRow.Children.Add(_readingCloseBtn);
            Grid.SetColumn(btnRow, 1);
            topRow.Children.Add(btnRow);

            _readingPanel.Children.Add(topRow);

            _readingCaptionBar = BubbleUiHelpers.BuildVoiceCaptionBar("说「往上滚 / 往下滚 / 切到+机器人名 / 回复 / 关闭」");
            _readingCaptionBar.Root.Margin = new Thickness(0, 7, 0, 0);
            // Keep compact 5-bar micro-waveform in Reading Bar (hide outer 2 bars cleanly)
            if (_readingCaptionBar.Bars.Length >= 7) {
                _readingCaptionBar.Bars[5].Visibility = Visibility.Collapsed;
                _readingCaptionBar.Bars[6].Visibility = Visibility.Collapsed;
            }
            _readingPanel.Children.Add(_readingCaptionBar.Root);

            _contentStack.Children.Add(_readingPanel);
        }

        private void RenderReadingOrcaBar(StateDto st) {
            if (st != null && st.ReadingBot != null && !string.IsNullOrWhiteSpace(st.ReadingBot.Name)) {
                bool hr = st.ReadingBot.HighRisk;
                _readingBotBadge.Background = hr ? GlassTheme.BgWarn : GlassTheme.BgBadgeBlue;
                _readingBotTitle.Foreground = hr ? GlassTheme.AccentAmber : GlassTheme.Blue;
                _readingBotTitle.Text = "正在看：" + st.ReadingBot.Name;
                BubbleUiHelpers.SetCaptionBarDefault(
                    _readingCaptionBar,
                    "说「往上滚 / 往下滚 / 回复 / 切到+机器人名 / 关闭」");
            } else {
                _readingBotBadge.Background = GlassTheme.BgBadgeBlue;
                _readingBotTitle.Foreground = GlassTheme.Blue;
                _readingBotTitle.Text = "Orca 页面滚动";
                BubbleUiHelpers.SetCaptionBarDefault(
                    _readingCaptionBar,
                    "说「往上滚 / 往下滚 / 切到+机器人名 / 关闭」");
            }
        }
    }
}
