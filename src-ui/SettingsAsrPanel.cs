using System.Windows;
using System.Windows.Controls;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>v7.0 speech recognition choice on the settings page: this computer, or a cloud service first.</summary>
    internal sealed partial class SettingsWindow {
        private Button _asrLocalBtn, _asrCloudBtn;
        private StackPanel _asrForm;
        private TextBox _asrUrlBox, _asrModelBox;
        private PasswordBox _asrKeyBox;
        private TextBlock _asrKeyStatus, _asrTestStatus;
        private Button _asrTestBtn;
        private bool _asrCloud, _hasSavedAsrKey;
        /// <summary>The saved local mode; `auto` also covers another local model named in the settings file.</summary>
        private string _asrLocalMode = "auto";

        private UIElement BuildAsrPanel() {
            var panel = new StackPanel { Orientation = Orientation.Vertical };
            panel.Children.Add(MakeFieldLabel("语音识别引擎"));
            _asrLocalBtn = BuildSegmentButton("本机高精度 SenseVoiceSmall（默认）");
            _asrLocalBtn.Click += (s, e) => SetAsrMode(false);
            _asrCloudBtn = BuildSegmentButton("云端高精度 ASR 优先（断网自动降级本机）");
            _asrCloudBtn.Click += (s, e) => SetAsrMode(true);
            var choices = new StackPanel { Orientation = Orientation.Vertical };
            choices.Children.Add(_asrLocalBtn);
            choices.Children.Add(_asrCloudBtn);
            panel.Children.Add(new Border {
                Background = GlassTheme.BgCard, BorderBrush = GlassTheme.BorderHairline, BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(9), Padding = new Thickness(3), Margin = new Thickness(0, 4, 0, 8), Child = choices
            });

            _asrForm = new StackPanel { Orientation = Orientation.Vertical, Margin = new Thickness(2, 0, 2, 6) };
            _asrForm.Children.Add(MakeFieldLabel("识别接口 URL（OpenAI 兼容，如 https://example.com/v1）"));
            _asrUrlBox = AsrField(new TextBox());
            _asrForm.Children.Add(_asrUrlBox);
            _asrForm.Children.Add(MakeFieldLabel("识别模型"));
            _asrModelBox = AsrField(new TextBox());
            _asrForm.Children.Add(_asrModelBox);
            _asrKeyStatus = MakeFieldLabel("识别 API Key");
            _asrForm.Children.Add(_asrKeyStatus);
            _asrKeyBox = AsrField(new PasswordBox());
            _asrForm.Children.Add(_asrKeyBox);
            _asrForm.Children.Add(new TextBlock {
                Text = "选择云端后，唤醒后说的每句话会上传到这个接口；2.5 秒内没有结果就用本机识别。",
                FontSize = 11, Foreground = GlassTheme.TextTertiary, TextWrapping = TextWrapping.Wrap
            });
            var testRow = new StackPanel { Orientation = Orientation.Horizontal, Margin = new Thickness(0, 8, 0, 0) };
            _asrTestBtn = GlassTheme.CreateSecondaryPill("测试识别", 28, 12, 78);
            _asrTestBtn.Click += (s, e) => TestAsr();
            _asrTestStatus = new TextBlock {
                Text = "只发送一段内置提示音，不含你的声音", FontSize = 11.5, Foreground = GlassTheme.TextTertiary,
                TextWrapping = TextWrapping.Wrap, MaxWidth = 300, VerticalAlignment = VerticalAlignment.Center, Margin = new Thickness(10, 0, 0, 0)
            };
            testRow.Children.Add(_asrTestBtn);
            testRow.Children.Add(_asrTestStatus);
            _asrForm.Children.Add(testRow);
            panel.Children.Add(_asrForm);
            SetAsrMode(false);
            return panel;
        }

        /// <summary>Tries what is in the boxes now, saved or not.</summary>
        private void TestAsr() {
            string problem = AsrProblem();
            if (problem != null) {
                ShowAsrTest(problem, GlassTheme.AccentAmber);
                return;
            }
            ShowAsrTest("正在测试识别...", GlassTheme.TextSecondary);
            if (_ipc != null && _ipc.SendTestAsrConnection(CurrentAsr())) {
                _asrTestBtn.IsEnabled = false;
            } else {
                ShowNotSent(_asrTestStatus, "没有测试");
            }
        }

        internal void ApplyAsrTest(CloudTestDto dto) {
            if (dto == null) return;
            _asrTestBtn.IsEnabled = true;
            if (dto.Ok) ShowAsrTest("识别接口可用（" + dto.LatencyMs + " ms）", GlassTheme.AccentGreen);
            else ShowAsrTest("测试失败：" + dto.Message, GlassTheme.AccentAmber);
        }

        private void ShowAsrTest(string text, Brush color) {
            _asrTestStatus.Text = text;
            _asrTestStatus.Foreground = color;
        }

        private static T AsrField<T>(T box) where T : Control {
            box.Height = 30;
            box.Margin = new Thickness(0, 4, 0, 8);
            box.Padding = new Thickness(8, 4, 8, 4);
            box.FontFamily = GlassTheme.UiFont;
            box.FontSize = 12.5;
            box.VerticalContentAlignment = VerticalAlignment.Center;
            box.Background = Brushes.White;
            box.BorderBrush = GlassTheme.BorderButton;
            box.BorderThickness = new Thickness(1);
            return box;
        }

        private void SetAsrMode(bool cloud) {
            _asrCloud = cloud;
            StyleSegment(_asrLocalBtn, !cloud);
            StyleSegment(_asrCloudBtn, cloud);
            _asrForm.Visibility = cloud ? Visibility.Visible : Visibility.Collapsed;
        }

        private void ApplyAsrSnapshot(SettingsSnapshotDto dto) {
            _hasSavedAsrKey = dto.HasAsrApiKey;
            if (dto.AsrMode != "cloud_first") _asrLocalMode = dto.AsrMode;
            _asrUrlBox.Text = dto.AsrCloudBaseUrl;
            _asrModelBox.Text = dto.AsrCloudModel;
            _asrKeyBox.Clear();
            _asrTestBtn.IsEnabled = true;
            _asrKeyStatus.Text = "识别 API Key · " + (dto.HasAsrApiKey ? "已加密保存（重新输入才会覆盖）" : "将通过 Windows DPAPI 加密保存");
            SetAsrMode(dto.AsrMode == "cloud_first");
        }

        /// <summary>Null when the form is complete, otherwise what is missing.</summary>
        private string AsrProblem() {
            if (!_asrCloud) return null;
            if (_asrUrlBox.Text.Trim().Length == 0) return "请填写识别接口 URL";
            if (_asrModelBox.Text.Trim().Length == 0) return "请填写识别模型";
            return _asrKeyBox.Password.Trim().Length == 0 && !_hasSavedAsrKey ? "首次启用云端识别请填写识别 API Key" : null;
        }

        private AsrSettings CurrentAsr() {
            string key = _asrKeyBox.Password.Trim();
            return new AsrSettings {
                Mode = _asrCloud ? "cloud_first" : _asrLocalMode,
                BaseUrl = _asrUrlBox.Text.Trim(), Model = _asrModelBox.Text.Trim(), ApiKey = key.Length == 0 ? null : key
            };
        }
    }
}
