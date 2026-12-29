using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>v7.1 settings for a noisy home. Shows what the core says and passes on clicks; it decides nothing.</summary>
    internal sealed partial class SettingsWindow {
        private CheckBox _rescueSwitch, _ownerFocusSwitch, _voiceprintSwitch;
        private Button _levelLooseBtn, _levelStandardBtn, _levelStrictBtn;
        private Button _ownerEnrollBtn, _ownerTestBtn, _ownerClearBtn, _voiceAbBtn;
        private TextBlock _voiceModels, _ownerStatus, _voiceAbStatus;
        private string _voiceLevel = "standard";
        private bool _ownerRecording, _voiceAbRunning;

        private UIElement BuildVoicePanel() {
            var panel = new StackPanel { Orientation = Orientation.Vertical, Margin = new Thickness(0, 2, 0, 12) };
            panel.Children.Add(MakeFieldLabel("嘈杂环境与主人声音（默认全部关闭，保存后生效）"));
            _rescueSwitch = VoiceSwitch(panel, "听不懂时降噪再听一次", "只在原声没听懂时用，只执行翻页、切换这类口令，绝不用来发消息。");
            _ownerFocusSwitch = VoiceSwitch(panel, "旁边有人说话时，只听主人", "需要先录主人声音。听不懂时多等约半秒，占约 270 MB 内存，待机时释放。");
            _voiceprintSwitch = VoiceSwitch(panel, "试验：尽量只认主人的声音说「确认发送」", "拿不准会请你再说一次，仍不像就只能点按钮。声音相近的人或录音回放可能骗过它，不能当门锁用。");

            _levelLooseBtn = LevelButton("宽松", "loose");
            _levelStandardBtn = LevelButton("标准", "standard");
            _levelStrictBtn = LevelButton("严格", "strict");
            var levels = new Grid();
            var buttons = new[] { _levelLooseBtn, _levelStandardBtn, _levelStrictBtn };
            for (int i = 0; i < buttons.Length; i++) {
                levels.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                Grid.SetColumn(buttons[i], i);
                levels.Children.Add(buttons[i]);
            }
            panel.Children.Add(new Border {
                Background = GlassTheme.BgCard, BorderBrush = GlassTheme.BorderHairline, BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(9), Padding = new Thickness(3), Margin = new Thickness(0, 2, 0, 8), Child = levels
            });

            var row = new WrapPanel();
            _ownerEnrollBtn = VoicePill(row, "录主人声音", 96);
            _ownerEnrollBtn.Click += (s, e) => SendVoice(_ownerRecording ? VoiceCommand.CancelEnroll : VoiceCommand.StartEnroll, _ownerStatus);
            _ownerTestBtn = VoicePill(row, "试一句", 70);
            _ownerTestBtn.Click += (s, e) => SendVoice(VoiceCommand.Test, _ownerStatus);
            _ownerClearBtn = VoicePill(row, "清除主人声音", 104);
            _ownerClearBtn.Click += (s, e) => SendVoice(VoiceCommand.Clear, _ownerStatus);
            _voiceAbBtn = VoicePill(row, "用评测录音比较", 112);
            _voiceAbBtn.Click += (s, e) => SendVoice(_voiceAbRunning ? VoiceCommand.StopComparing : VoiceCommand.Compare, _voiceAbStatus);
            panel.Children.Add(row);
            _ownerStatus = VoiceNote(panel);
            _voiceAbStatus = VoiceNote(panel);
            _voiceModels = VoiceNote(panel);
            SetVoiceLevel("standard");
            ShowOwnerButtons(false);
            return panel;
        }

        private CheckBox VoiceSwitch(StackPanel panel, string title, string about) {
            var box = new CheckBox {
                IsChecked = false, FontFamily = GlassTheme.UiFont, FontSize = 12.5, Foreground = GlassTheme.TextPrimary,
                VerticalContentAlignment = VerticalAlignment.Center, Margin = new Thickness(0, 4, 0, 0),
                Content = new TextBlock { Text = title, TextWrapping = TextWrapping.Wrap }
            };
            panel.Children.Add(box);
            panel.Children.Add(new TextBlock {
                Text = about, FontSize = 11, Foreground = GlassTheme.TextTertiary, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 2, 0, 6)
            });
            return box;
        }

        private static Button VoicePill(Panel row, string text, double width) {
            var b = GlassTheme.CreateSecondaryPill(text, 28, 12, width);
            b.Margin = new Thickness(0, 0, 8, 6);
            row.Children.Add(b);
            return b;
        }

        private static TextBlock VoiceNote(StackPanel panel) {
            var t = new TextBlock { FontSize = 11.5, Foreground = GlassTheme.TextTertiary, TextWrapping = TextWrapping.Wrap, Margin = new Thickness(0, 2, 0, 2) };
            panel.Children.Add(t);
            return t;
        }

        private Button LevelButton(string text, string level) {
            var b = BuildSegmentButton(text);
            b.Click += (s, e) => SetVoiceLevel(level);
            return b;
        }

        private void SetVoiceLevel(string level) {
            _voiceLevel = level == "loose" || level == "strict" ? level : "standard";
            StyleSegment(_levelLooseBtn, _voiceLevel == "loose");
            StyleSegment(_levelStandardBtn, _voiceLevel == "standard");
            StyleSegment(_levelStrictBtn, _voiceLevel == "strict");
        }

        private void SendVoice(VoiceCommand cmd, TextBlock status) {
            if (_ipc == null || !_ipc.SendVoiceCommand(cmd)) ShowNotSent(status, "没有执行");
        }

        private void ShowOwnerButtons(bool enrolled) {
            _ownerEnrollBtn.Content = _ownerRecording ? "停止" : enrolled ? "重录主人声音" : "录主人声音";
            _ownerTestBtn.IsEnabled = enrolled && !_ownerRecording;
            _ownerClearBtn.IsEnabled = enrolled && !_ownerRecording;
        }

        private void ApplyVoiceSnapshot(VoiceStateDto dto) {
            _rescueSwitch.IsChecked = dto.Settings.Rescue;
            _ownerFocusSwitch.IsChecked = dto.Settings.OwnerFocus;
            _voiceprintSwitch.IsChecked = dto.Settings.Voiceprint;
            SetVoiceLevel(dto.Settings.Level);
            ShowOwnerButtons(dto.Enrolled);
            if (!_ownerRecording && _ownerStatus.Text.Length == 0) {
                _ownerStatus.Text = dto.Enrolled ? "已录主人声音，加密保存在这台电脑" : "还没有录主人声音，「只听主人」和「只有主人能发送」不起作用";
            }
            _voiceModels.Text = "模型：降噪" + StateText(dto.DenoiseState) + "，只听主人" + StateText(dto.OwnerFocusState) + "，声纹" + StateText(dto.SpeakerState);
        }

        internal static string StateText(string state) {
            switch (state) {
                case "available": case "ready": return "可用";
                case "loading": return "正在加载";
                case "missing": return "未安装";
                case "invalid": return "文件不完整";
                case "failed": return "加载失败";
                default: return "未知";
            }
        }

        private VoiceSettings CurrentVoice() {
            return new VoiceSettings {
                Rescue = _rescueSwitch.IsChecked == true, OwnerFocus = _ownerFocusSwitch.IsChecked == true,
                Voiceprint = _voiceprintSwitch.IsChecked == true, Level = _voiceLevel
            };
        }

        internal void ApplyOwnerVoiceStatus(OwnerVoiceStatusDto dto) {
            _ownerRecording = dto.Active;
            ShowOwnerButtons(dto.Enrolled);
            string step = dto.Active && dto.Step > 0 && dto.Total > 1 ? "（" + dto.Step + "/" + dto.Total + "）" : "";
            string quality = !dto.Active && dto.Quality > 0 ? "，几句之间的相似度 " + dto.Quality.ToString("0.00") : "";
            if (dto.Hint.Length > 0) ShowVoice(_ownerStatus, step + dto.Hint + quality, dto.Active ? GlassTheme.Blue : dto.Ok ? GlassTheme.AccentGreen : GlassTheme.AccentAmber);
        }

        internal void ApplyOwnerVoiceTest(OwnerVoiceTestDto dto) {
            string text = dto.Ok ? "相似度 " + dto.Score.ToString("0.00") + (dto.Passed ? "，当前档位会放行" : "，当前档位不会直接放行") : dto.Message;
            ShowVoice(_ownerStatus, text, dto.Ok && dto.Passed ? GlassTheme.AccentGreen : GlassTheme.AccentAmber);
        }

        internal void ApplyVoiceAb(VoiceAbDto dto) {
            _voiceAbRunning = dto.Active;
            _voiceAbBtn.Content = dto.Active ? "停止比较" : "用评测录音比较";
            ShowVoice(_voiceAbStatus, VoiceAbText(dto), dto.Error.Length > 0 ? GlassTheme.AccentAmber : GlassTheme.TextSecondary);
        }

        internal static string VoiceAbText(VoiceAbDto dto) {
            if (dto.Error.Length > 0) return dto.Error;
            var text = new StringBuilder(dto.Active ? "正在比较 " + dto.Done + "/" + dto.Total + "：" : "听懂的比例：");
            for (int i = 0; i < dto.Rows.Count; i++) {
                var r = dto.Rows[i];
                if (i > 0) text.Append("，");
                text.Append(r.Name).Append(r.Total == 0 ? " 不可用" : " " + r.Understood + "/" + r.Total);
            }
            return text.ToString();
        }

        private static void ShowVoice(TextBlock block, string text, Brush color) {
            block.Text = text;
            block.Foreground = color;
        }
    }
}
