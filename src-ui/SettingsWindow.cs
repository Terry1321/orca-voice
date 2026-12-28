using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Threading;

namespace OrcaVoiceV5 {
    /// <summary>
    /// Unified macOS Acrylic frosted-glass Settings & Voice Enrollment window:
    /// - Tab 1: 声音校准 (Siri-style 3-pass enrollment for 「小冰小冰」)
    /// - Tab 2: 模型与云端 API (Local Qwen3-0.6B <-> OpenAI-Compatible Cloud API, DPAPI key, /models, reasoning effort)
    /// Zero icons, zero emoji, zero dotted focus rings, zero hardcoded secrets or URLs.
    /// </summary>
    internal sealed partial class SettingsWindow : Window {
        [DllImport("user32.dll")]
        private static extern bool SetForegroundWindow(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool BringWindowToTop(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

        [DllImport("user32.dll")]
        private static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);

        [DllImport("user32.dll")]
        private static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);

        [DllImport("kernel32.dll")]
        private static extern uint GetCurrentThreadId();

        internal bool AllowRealClose { get; set; }
        internal event Func<string, HotkeyApplyResult> WakeHotkeyChangeRequested;

        private readonly CoreIpcClient _ipc;
        private IntPtr _hwnd = IntPtr.Zero;
        private bool _isCloudMode = false;
        private bool _hasSavedKey = false;
        private bool _enrollingActive = false;
        private string _currentWakeWord = "小冰小冰";
        private string _currentWakeHotkey = "ctrl_alt_space";
        private int _currentContinuousListenSec = 30;
        private TextBlock _headerSubtitle;
        private TextBlock _wakeWordTitleBlock;
        private ComboBox _hotkeyCombo;
        private TextBlock _hotkeyStatusBlock;
        private Button _btnApplyHotkey;

        // Top segmented tabs
        private readonly Button _tabEnrollBtn;
        private readonly Button _tabCloudBtn;
        private readonly ScrollViewer _enrollScrollViewer;
        private readonly StackPanel _enrollPanel;
        private readonly StackPanel _cloudPanel;

        // Enrollment controls
        private readonly Border _enrollBadge;
        private readonly TextBlock _enrollBadgeText;
        private readonly TextBlock _enrollPromptBlock;
        private readonly TextBlock _enrollStepLabel;
        private readonly Border[] _progressSegs = new Border[3];
        private readonly Border[] _enrollWaveBars = new Border[7];
        private readonly TextBlock _enrollDetailBlock;
        private readonly Button _btnStartEnroll;
        private readonly Button _btnRetryPass;
        private readonly Button _btnClearEnroll;

        // Cloud & Model controls
        private readonly Button _engLocalBtn;
        private readonly Button _engCloudBtn;
        private readonly Border _cloudFormCard;
        private readonly ComboBox _wireCombo;
        private readonly TextBox _urlBox;
        private readonly PasswordBox _keyBox;
        private readonly TextBlock _keyStatusBlock;
        private readonly ComboBox _modelCombo;
        private readonly ComboBox _effortCombo;
        private readonly TextBlock _cloudStatusBlock;
        private readonly Button _btnFetchModels;
        private readonly Button _btnTestConn;
        private readonly Button _btnSave;

        // Smooth waveform animation
        private readonly DispatcherTimer _animTimer;
        private double _animPhase = 0;
        private readonly double[] _barTargets = new double[] { 0.16, 0.24, 0.34, 0.42, 0.34, 0.24, 0.16 };
        private readonly double[] _barCurrent = new double[] { 0.14, 0.14, 0.14, 0.14, 0.14, 0.14, 0.14 };

        internal SettingsWindow(CoreIpcClient ipc) {
            _ipc = ipc;
            Title = "小冰小冰";
            Width = 480;
            SizeToContent = SizeToContent.Height;
            WindowStartupLocation = WindowStartupLocation.CenterScreen;
            GlassTheme.ConfigureGlassWindow(this);
            Topmost = false;
            ShowInTaskbar = true;
            try {
                string icoPath = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "app-icon-xiaoka.ico");
                if (File.Exists(icoPath)) {
                    Icon = System.Windows.Media.Imaging.BitmapFrame.Create(new Uri(icoPath, UriKind.Absolute));
                }
            } catch (Exception ex) {
                UiLogger.Warn("Settings", "Load window icon failed: " + ex.Message);
            }

            // Suppress ComboBox / PasswordBox dotted focus rings cleanly too
            var noFocusPb = new Style(typeof(PasswordBox));
            noFocusPb.Setters.Add(new Setter(FrameworkElement.FocusVisualStyleProperty, null));
            Resources[typeof(PasswordBox)] = noFocusPb;

            var noFocusCb = new Style(typeof(ComboBox));
            noFocusCb.Setters.Add(new Setter(FrameworkElement.FocusVisualStyleProperty, null));
            Resources[typeof(ComboBox)] = noFocusCb;

            var outer = new Border {
                Background = GlassTheme.BgBubble,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(0),
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(20, 18, 20, 18)
            };
            var root = new StackPanel { Orientation = Orientation.Vertical };
            outer.Child = root;
            Content = outer;

            // Draggable header + segmented tab switch
            var headerGrid = new Grid { Margin = new Thickness(0, 0, 0, 14) };
            headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            headerGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            headerGrid.MouseLeftButtonDown += (s, e) => {
                if (e.ButtonState == MouseButtonState.Pressed) {
                    try { DragMove(); } catch { }
                }
            };

            var titleStack = new StackPanel { Orientation = Orientation.Vertical };
            titleStack.Children.Add(new TextBlock {
                Text = "小冰小冰",
                FontSize = 16,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary
            });
            _headerSubtitle = new TextBlock {
                Text = "「小冰小冰」 · 快捷键 Ctrl+Alt+Space",
                FontSize = 11.5,
                Foreground = GlassTheme.TextTertiary,
                TextTrimming = TextTrimming.CharacterEllipsis,
                Margin = new Thickness(0, 2, 8, 0)
            };
            titleStack.Children.Add(_headerSubtitle);
            Grid.SetColumn(titleStack, 0);
            headerGrid.Children.Add(titleStack);

            var topBtnRow = new StackPanel {
                Orientation = Orientation.Horizontal,
                VerticalAlignment = VerticalAlignment.Center
            };
            var topNeedsBtn = GlassTheme.CreateSecondaryPill("待处理", 28, 12, 56);
            topNeedsBtn.Click += (s, e) => {
                CloseWindowCleanly();
                if (_ipc != null) _ipc.SendCommand("check_needs_you");
            };
            var topHide = GlassTheme.CreateSecondaryPill("隐藏", 28, 12, 48);
            topHide.Margin = new Thickness(6, 0, 0, 0);
            topHide.Click += (s, e) => CloseWindowCleanly();

            var topExit = GlassTheme.CreateSecondaryPill("退出程序", 28, 12, 68);
            topExit.Margin = new Thickness(6, 0, 0, 0);
            topExit.Foreground = GlassTheme.AccentAmber;
            topExit.Click += (s, e) => {
                UiLogger.Info("App", "User clicked 退出程序 in SettingsWindow");
                AllowRealClose = true;
                if (Application.Current != null) Application.Current.Shutdown();
            };

            topBtnRow.Children.Add(topNeedsBtn);
            topBtnRow.Children.Add(topHide);
            topBtnRow.Children.Add(topExit);
            Grid.SetColumn(topBtnRow, 1);
            headerGrid.Children.Add(topBtnRow);
            root.Children.Add(headerGrid);

            // Segmented control: 声音校准 | 模型与云端 API
            var segBorder = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(3),
                Margin = new Thickness(0, 0, 0, 14)
            };
            var segGrid = new Grid();
            segGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            segGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            _tabEnrollBtn = BuildSegmentButton("声音校准");
            _tabEnrollBtn.Click += (s, e) => SelectTab("enroll");
            Grid.SetColumn(_tabEnrollBtn, 0);
            segGrid.Children.Add(_tabEnrollBtn);

            _tabCloudBtn = BuildSegmentButton("模型与云端 API");
            _tabCloudBtn.Click += (s, e) => SelectTab("cloud");
            Grid.SetColumn(_tabCloudBtn, 1);
            segGrid.Children.Add(_tabCloudBtn);

            segBorder.Child = segGrid;
            root.Children.Add(segBorder);

            // =====================================================================
            // TAB 1: 声音校准 (Siri-style 3-pass enrollment)
            // =====================================================================
            _enrollPanel = new StackPanel { Orientation = Orientation.Vertical };

            var statusRow = new Grid { Margin = new Thickness(0, 0, 0, 10) };
            statusRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            statusRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });

            _wakeWordTitleBlock = new TextBlock {
                Text = "唤醒词：小冰小冰",
                FontSize = 13.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            };
            statusRow.Children.Add(_wakeWordTitleBlock);

            _enrollBadge = new Border {
                Background = GlassTheme.BgBadgeBlue,
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(10, 3, 10, 3),
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center
            };
            _enrollBadgeText = new TextBlock {
                Text = "未校准 · 当前使用通用唤醒",
                FontSize = 11.5,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.Blue
            };
            _enrollBadge.Child = _enrollBadgeText;
            Grid.SetColumn(_enrollBadge, 1);
            statusRow.Children.Add(_enrollBadge);
            _enrollPanel.Children.Add(statusRow);

            // Siri-style recording card
            var recCard = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(12),
                Padding = new Thickness(16, 16, 16, 16),
                Margin = new Thickness(0, 0, 0, 12)
            };
            var recStack = new StackPanel { Orientation = Orientation.Vertical };

            _enrollPromptBlock = new TextBlock {
                Text = "可直接喊「小冰小冰」唤醒；录 3 遍「小冰小冰」可开启个人声线校准",
                FontSize = 14,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextPrimary,
                TextWrapping = TextWrapping.Wrap,
                TextAlignment = TextAlignment.Center,
                Margin = new Thickness(0, 0, 0, 14)
            };
            recStack.Children.Add(_enrollPromptBlock);

            // 7 fluid waveform bars centered
            var waveHost = new StackPanel {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Center,
                Height = 36,
                Margin = new Thickness(0, 0, 0, 12)
            };
            for (int i = 0; i < 7; i++) {
                var bar = new Border {
                    Width = 4.5,
                    Height = 8,
                    CornerRadius = new CornerRadius(2.25),
                    Background = GlassTheme.WaveGradient,
                    VerticalAlignment = VerticalAlignment.Center,
                    Margin = new Thickness(i == 0 ? 0 : 4, 0, 0, 0)
                };
                _enrollWaveBars[i] = bar;
                waveHost.Children.Add(bar);
            }
            recStack.Children.Add(waveHost);

            // 3-segment progress bar
            var progGrid = new Grid { Margin = new Thickness(12, 0, 12, 6) };
            for (int i = 0; i < 3; i++) {
                progGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
                var seg = new Border {
                    Height = 5,
                    CornerRadius = new CornerRadius(2.5),
                    Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x22, 0x00, 0x71, 0xE3)),
                    Margin = new Thickness(i == 0 ? 0 : 6, 0, 0, 0)
                };
                _progressSegs[i] = seg;
                Grid.SetColumn(seg, i);
                progGrid.Children.Add(seg);
            }
            recStack.Children.Add(progGrid);

            _enrollStepLabel = new TextBlock {
                Text = "点击下方「开始录制」开始 3 遍声音校准",
                FontSize = 12,
                Foreground = GlassTheme.TextSecondary,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 4, 0, 0)
            };
            recStack.Children.Add(_enrollStepLabel);

            _enrollDetailBlock = new TextBlock {
                Text = "录音仅保存在本机，绝不上传任何音频",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                HorizontalAlignment = HorizontalAlignment.Center,
                Margin = new Thickness(0, 6, 0, 0)
            };
            recStack.Children.Add(_enrollDetailBlock);

            recCard.Child = recStack;
            _enrollPanel.Children.Add(recCard);

            // Enrollment action buttons
            var enrollBtns = new StackPanel {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Right
            };
            _btnStartEnroll = GlassTheme.CreatePrimaryPill("开始录制", 30, 12.5, 84);
            _btnStartEnroll.Click += (s, e) => {
                if (_ipc != null) _ipc.SendCommand("start_enroll");
            };
            _btnRetryPass = GlassTheme.CreateSecondaryPill("重录本遍", 30, 12.5, 76);
            _btnRetryPass.Margin = new Thickness(8, 0, 0, 0);
            _btnRetryPass.Visibility = Visibility.Collapsed;
            _btnRetryPass.Click += (s, e) => {
                if (_ipc != null) _ipc.SendCommand("enroll_retry_step");
            };
            _btnClearEnroll = GlassTheme.CreateSecondaryPill("清除校准", 30, 12.5, 76);
            _btnClearEnroll.Margin = new Thickness(8, 0, 0, 0);
            _btnClearEnroll.Click += (s, e) => {
                if (_ipc != null) _ipc.SendCommand("enroll_clear");
            };
            enrollBtns.Children.Add(_btnStartEnroll);
            enrollBtns.Children.Add(_btnRetryPass);
            enrollBtns.Children.Add(_btnClearEnroll);
            _enrollPanel.Children.Add(enrollBtns);

            // v6.2.0: Curated 11-Command Personal DTW Calibration + Continuous Listen section
            BuildCmdEnrollSection(_enrollPanel);
            BuildContinuousListenSection(_enrollPanel);

            // Global Wake Hotkey card (v5.5: configurable or disabled for zero conflict!)
            var hotkeyCard = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(14, 11, 14, 11),
                Margin = new Thickness(0, 14, 0, 0)
            };
            var hkStack = new StackPanel { Orientation = Orientation.Vertical };
            var hkHead = new Grid { Margin = new Thickness(0, 0, 0, 6) };
            hkHead.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            hkHead.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            hkHead.Children.Add(new TextBlock {
                Text = "全局唤醒快捷键",
                FontSize = 12.5,
                FontWeight = FontWeights.SemiBold,
                Foreground = GlassTheme.TextPrimary,
                VerticalAlignment = VerticalAlignment.Center
            });
            var hkHint = new TextBlock {
                Text = "与其他软件快捷键冲突时可改键或关闭",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(hkHint, 1);
            hkHead.Children.Add(hkHint);
            hkStack.Children.Add(hkHead);

            var hkRow = new Grid();
            hkRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            hkRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });

            _hotkeyCombo = new ComboBox {
                Height = 29,
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center
            };
            _hotkeyCombo.Items.Add(new ComboItem("Ctrl + Alt + Space（默认）", "ctrl_alt_space"));
            _hotkeyCombo.Items.Add(new ComboItem("Alt + Shift + Space", "alt_shift_space"));
            _hotkeyCombo.Items.Add(new ComboItem("F9（单键呼出）", "f9"));
            _hotkeyCombo.Items.Add(new ComboItem("仅语音唤醒（关闭快捷键）", "disabled"));
            _hotkeyCombo.SelectedIndex = 0;
            Grid.SetColumn(_hotkeyCombo, 0);
            hkRow.Children.Add(_hotkeyCombo);

            _btnApplyHotkey = GlassTheme.CreatePrimaryPill("应用", 29, 12, 60);
            _btnApplyHotkey.Margin = new Thickness(8, 0, 0, 0);
            _btnApplyHotkey.Click += (s, e) => SaveHotkeySetting();
            Grid.SetColumn(_btnApplyHotkey, 1);
            hkRow.Children.Add(_btnApplyHotkey);
            hkStack.Children.Add(hkRow);

            _hotkeyStatusBlock = new TextBlock {
                Text = "当前快捷键：Ctrl + Alt + Space · 卡片浮窗默认不抢占焦点",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                Margin = new Thickness(0, 6, 0, 0)
            };
            hkStack.Children.Add(_hotkeyStatusBlock);
            hotkeyCard.Child = hkStack;
            _enrollPanel.Children.Add(hotkeyCard);

            _enrollScrollViewer = new ScrollViewer {
                Content = _enrollPanel,
                VerticalScrollBarVisibility = ScrollBarVisibility.Auto,
                HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                MaxHeight = Math.Max(460, SystemParameters.WorkArea.Height * 0.78)
            };
            root.Children.Add(_enrollScrollViewer);

            // =====================================================================
            // TAB 2: 模型与云端 API
            // =====================================================================
            _cloudPanel = new StackPanel { Orientation = Orientation.Vertical, Visibility = Visibility.Collapsed };

            _cloudPanel.Children.Add(BuildAsrPanel());
            _cloudPanel.Children.Add(MakeFieldLabel("意图理解引擎"));
            var engBorder = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(9),
                Padding = new Thickness(3),
                Margin = new Thickness(0, 4, 0, 12)
            };
            var engGrid = new Grid();
            engGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            engGrid.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            _engLocalBtn = BuildSegmentButton("本机离线（Qwen3-0.6B）");
            _engLocalBtn.Click += (s, e) => SetEngineMode(false);
            Grid.SetColumn(_engLocalBtn, 0);
            engGrid.Children.Add(_engLocalBtn);

            _engCloudBtn = BuildSegmentButton("云端接口（OpenAI / Codex 兼容）");
            _engCloudBtn.Click += (s, e) => SetEngineMode(true);
            Grid.SetColumn(_engCloudBtn, 1);
            engGrid.Children.Add(_engCloudBtn);
            engBorder.Child = engGrid;
            _cloudPanel.Children.Add(engBorder);

            _cloudFormCard = new Border {
                Background = GlassTheme.BgCard,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(1),
                CornerRadius = new CornerRadius(11),
                Padding = new Thickness(14, 12, 14, 12),
                Margin = new Thickness(0, 0, 0, 10)
            };
            var form = new StackPanel { Orientation = Orientation.Vertical };

            // Row 1: Wire API protocol
            form.Children.Add(MakeFieldLabel("接口协议"));
            _wireCombo = new ComboBox {
                Height = 30,
                Margin = new Thickness(0, 4, 0, 10),
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center
            };
            _wireCombo.Items.Add(new ComboItem("Responses（OpenAI Responses / Codex）", "responses"));
            _wireCombo.Items.Add(new ComboItem("Chat Completions（OpenAI 通用）", "chat_completions"));
            _wireCombo.SelectedIndex = 0;
            form.Children.Add(_wireCombo);

            // Row 2: API URL + Read local Codex config button
            var urlLabelRow = new Grid();
            urlLabelRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            urlLabelRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            urlLabelRow.Children.Add(MakeFieldLabel("API URL"));
            var btnReadCodex = GlassTheme.CreateSecondaryPill("读取本机 Codex 配置", 22, 11, 110);
            btnReadCodex.Click += (s, e) => ReadLocalCodexConfig();
            Grid.SetColumn(btnReadCodex, 1);
            urlLabelRow.Children.Add(btnReadCodex);
            form.Children.Add(urlLabelRow);

            _urlBox = new TextBox {
                Height = 30,
                Margin = new Thickness(0, 4, 0, 10),
                Padding = new Thickness(8, 4, 8, 4),
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center,
                Background = System.Windows.Media.Brushes.White,
                BorderBrush = GlassTheme.BorderButton,
                BorderThickness = new Thickness(1)
            };
            form.Children.Add(_urlBox);

            // Row 3: API Key (PasswordBox + DPAPI status)
            var keyLabelRow = new Grid();
            keyLabelRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            keyLabelRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            keyLabelRow.Children.Add(MakeFieldLabel("API Key"));
            _keyStatusBlock = new TextBlock {
                Text = "将通过 Windows DPAPI 本机加密保存",
                FontSize = 11,
                Foreground = GlassTheme.TextTertiary,
                HorizontalAlignment = HorizontalAlignment.Right,
                VerticalAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(_keyStatusBlock, 1);
            keyLabelRow.Children.Add(_keyStatusBlock);
            form.Children.Add(keyLabelRow);

            _keyBox = new PasswordBox {
                Height = 30,
                Margin = new Thickness(0, 4, 0, 10),
                Padding = new Thickness(8, 4, 8, 4),
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center,
                Background = System.Windows.Media.Brushes.White,
                BorderBrush = GlassTheme.BorderButton,
                BorderThickness = new Thickness(1)
            };
            form.Children.Add(_keyBox);

            // Row 4: Model selection + Fetch /models
            form.Children.Add(MakeFieldLabel("模型选择"));
            var modelRow = new Grid { Margin = new Thickness(0, 4, 0, 10) };
            modelRow.ColumnDefinitions.Add(new ColumnDefinition { Width = new GridLength(1, GridUnitType.Star) });
            modelRow.ColumnDefinitions.Add(new ColumnDefinition { Width = GridLength.Auto });
            _modelCombo = new ComboBox {
                IsEditable = true,
                Height = 30,
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center
            };
            Grid.SetColumn(_modelCombo, 0);
            modelRow.Children.Add(_modelCombo);

            _btnFetchModels = GlassTheme.CreateSecondaryPill("拉取模型", 30, 12, 72);
            _btnFetchModels.Margin = new Thickness(8, 0, 0, 0);
            _btnFetchModels.Click += (s, e) => {
                _cloudStatusBlock.Foreground = GlassTheme.TextSecondary;
                _cloudStatusBlock.Text = "正在拉取模型列表...";
                if (_ipc == null || !_ipc.SendFetchCloudModels(_urlBox.Text ?? "", _keyBox.Password)) ShowNotSent(_cloudStatusBlock, "没有拉取");
            };
            Grid.SetColumn(_btnFetchModels, 1);
            modelRow.Children.Add(_btnFetchModels);
            form.Children.Add(modelRow);

            // Row 5: Reasoning effort
            form.Children.Add(MakeFieldLabel("思维深度"));
            _effortCombo = new ComboBox {
                Height = 30,
                Margin = new Thickness(0, 4, 0, 2),
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                VerticalContentAlignment = VerticalAlignment.Center
            };
            _effortCombo.Items.Add(new ComboItem("关闭（最快，推荐）", "none"));
            _effortCombo.Items.Add(new ComboItem("低", "low"));
            _effortCombo.Items.Add(new ComboItem("中", "medium"));
            _effortCombo.Items.Add(new ComboItem("高", "high"));
            _effortCombo.SelectedIndex = 0;
            form.Children.Add(_effortCombo);

            _cloudFormCard.Child = form;
            _cloudPanel.Children.Add(_cloudFormCard);

            _cloudStatusBlock = new TextBlock {
                Text = "切换为本机离线时自动启用 Qwen3-0.6B，切至云端后自动释放本机模型内存",
                FontSize = 11.5,
                Foreground = GlassTheme.TextTertiary,
                TextWrapping = TextWrapping.Wrap,
                Margin = new Thickness(2, 0, 2, 10)
            };
            _cloudPanel.Children.Add(_cloudStatusBlock);

            var cloudBtns = new StackPanel {
                Orientation = Orientation.Horizontal,
                HorizontalAlignment = HorizontalAlignment.Right
            };
            _btnTestConn = GlassTheme.CreateSecondaryPill("测试连接", 30, 12.5, 78);
            _btnTestConn.Click += (s, e) => {
                _cloudStatusBlock.Foreground = GlassTheme.TextSecondary;
                _cloudStatusBlock.Text = "正在测试连接...";
                if (_ipc == null || !_ipc.SendTestCloudConnection(
                        _urlBox.Text ?? "",
                        SelectedComboVal(_wireCombo, "responses"),
                        (_modelCombo.Text ?? "").Trim(),
                        SelectedComboVal(_effortCombo, "none"),
                        _keyBox.Password)) ShowNotSent(_cloudStatusBlock, "没有测试");
            };
            _btnSave = GlassTheme.CreatePrimaryPill("保存并生效", 30, 12.5, 92);
            _btnSave.Margin = new Thickness(8, 0, 0, 0);
            _btnSave.Click += (s, e) => SaveCloudSettings();

            var btnCloudClose = GlassTheme.CreateSecondaryPill("隐藏", 30, 12.5, 56);
            btnCloudClose.Margin = new Thickness(8, 0, 0, 0);
            btnCloudClose.Click += (s, e) => CloseWindowCleanly();

            cloudBtns.Children.Add(_btnTestConn);
            cloudBtns.Children.Add(_btnSave);
            cloudBtns.Children.Add(btnCloudClose);
            _cloudPanel.Children.Add(cloudBtns);

            root.Children.Add(new ScrollViewer {
                Content = _cloudPanel, VerticalScrollBarVisibility = ScrollBarVisibility.Auto, HorizontalScrollBarVisibility = ScrollBarVisibility.Disabled,
                MaxHeight = Math.Max(460, SystemParameters.WorkArea.Height * 0.8)
            });

            _animTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(33) };
            _animTimer.Tick += OnAnimTick;

            PreviewKeyDown += (s, e) => {
                if (e.Key == Key.Escape) {
                    e.Handled = true;
                    CloseWindowCleanly();
                }
            };

            SourceInitialized += (s, e) => {
                _hwnd = new WindowInteropHelper(this).Handle;
                var src = HwndSource.FromHwnd(_hwnd);
                if (src != null && src.CompositionTarget != null) {
                    src.CompositionTarget.BackgroundColor = Colors.Transparent;
                }
                // P2 fix: pass isOverlayToolWindow=false so SettingsWindow is NOT forced TOOLWINDOW|TOPMOST!
                GlassTheme.ApplyFrostedGlass(_hwnd, false);
            };

            Closing += (s, e) => {
                if (_enrollingActive && _ipc != null) {
                    _ipc.SendCommand("enroll_cancel");
                    _enrollingActive = false;
                }
                _animTimer.Stop();
                if (!AllowRealClose) {
                    e.Cancel = true;
                    Hide();
                    if (_ipc != null) _ipc.SendSettingsVisibility(false);
                    UiLogger.Info("Settings", "SettingsWindow hidden on Closing (reusable)");
                }
            };

            SelectTab("enroll");
            SetEngineMode(false);
        }

        private sealed class ComboItem {
            public readonly string Label;
            public readonly string Value;
            public ComboItem(string label, string value) { Label = label; Value = value; }
            public override string ToString() { return Label; }
        }

        private static string SelectedComboVal(ComboBox cb, string fallback) {
            var item = cb.SelectedItem as ComboItem;
            return item != null ? item.Value : fallback;
        }

        private static void SelectComboByVal(ComboBox cb, string value) {
            for (int i = 0; i < cb.Items.Count; i++) {
                var item = cb.Items[i] as ComboItem;
                if (item != null && string.Equals(item.Value, value, StringComparison.OrdinalIgnoreCase)) {
                    cb.SelectedIndex = i;
                    return;
                }
            }
            if (cb.Items.Count > 0) cb.SelectedIndex = 0;
        }

        private static TextBlock MakeFieldLabel(string text) {
            return new TextBlock {
                Text = text,
                FontSize = 12,
                FontWeight = FontWeights.Medium,
                Foreground = GlassTheme.TextSecondary,
                VerticalAlignment = VerticalAlignment.Center
            };
        }

        private static Button BuildSegmentButton(string text) {
            var btn = new Button {
                Content = text,
                Height = 28,
                FontFamily = GlassTheme.UiFont,
                FontSize = 12.5,
                FontWeight = FontWeights.Medium,
                BorderThickness = new Thickness(0),
                Cursor = Cursors.Hand,
                Focusable = false,
                FocusVisualStyle = null
            };
            var tpl = new ControlTemplate(typeof(Button));
            var bd = new FrameworkElementFactory(typeof(Border));
            bd.SetValue(Border.CornerRadiusProperty, new CornerRadius(7));
            bd.SetBinding(Border.BackgroundProperty, new System.Windows.Data.Binding("Background") { RelativeSource = System.Windows.Data.RelativeSource.TemplatedParent });
            var cp = new FrameworkElementFactory(typeof(ContentPresenter));
            cp.SetValue(FrameworkElement.HorizontalAlignmentProperty, HorizontalAlignment.Center);
            cp.SetValue(FrameworkElement.VerticalAlignmentProperty, VerticalAlignment.Center);
            bd.AppendChild(cp);
            tpl.VisualTree = bd;
            btn.Template = tpl;
            return btn;
        }

        private static void StyleSegment(Button btn, bool active) {
            btn.Background = active ? GlassTheme.Blue : System.Windows.Media.Brushes.Transparent;
            btn.Foreground = active ? GlassTheme.TextWhite : GlassTheme.TextSecondary;
        }

        internal void SelectTab(string tab) {
            bool isCloud = string.Equals(tab, "cloud", StringComparison.OrdinalIgnoreCase);
            StyleSegment(_tabEnrollBtn, !isCloud);
            StyleSegment(_tabCloudBtn, isCloud);
            _enrollScrollViewer.Visibility = isCloud ? Visibility.Collapsed : Visibility.Visible;
            _cloudPanel.Visibility = isCloud ? Visibility.Visible : Visibility.Collapsed;
            if (!isCloud && !_animTimer.IsEnabled) _animTimer.Start();
            UpdateLayout();
        }

        internal void SetEngineMode(bool cloud) {
            _isCloudMode = cloud;
            StyleSegment(_engLocalBtn, !cloud);
            StyleSegment(_engCloudBtn, cloud);
            _cloudFormCard.IsEnabled = cloud;
            _cloudFormCard.Opacity = cloud ? 1.0 : 0.45;
            _btnTestConn.IsEnabled = cloud;
        }

        internal void ApplySettingsSnapshot(SettingsSnapshotDto dto) {
            if (dto == null) return;
            _hasSavedKey = dto.HasApiKey;
            ApplyAsrSnapshot(dto);
            SetEngineMode(string.Equals(dto.RouterBackend, "cloud_api", StringComparison.OrdinalIgnoreCase));
            SelectComboByVal(_wireCombo, dto.CloudWireApi);
            _urlBox.Text = dto.CloudBaseUrl ?? "";
            _modelCombo.Text = dto.CloudModel ?? "";
            SelectComboByVal(_effortCombo, dto.CloudReasoningEffort);
            _currentWakeWord = string.IsNullOrWhiteSpace(dto.WakeWord) ? "小冰小冰" : dto.WakeWord;
            if (_wakeWordTitleBlock != null) _wakeWordTitleBlock.Text = "唤醒词：" + _currentWakeWord;
            _currentWakeHotkey = string.IsNullOrWhiteSpace(dto.WakeHotkey) ? "ctrl_alt_space" : dto.WakeHotkey;
            SelectComboByVal(_hotkeyCombo, _currentWakeHotkey);
            UpdateHotkeySubtitle(_currentWakeHotkey);
            ApplyContinuousListenSetting(dto.ContinuousListenSec);
            _keyBox.Clear();
            _keyStatusBlock.Text = dto.HasApiKey
                ? "已安全加密保存（重新输入才会覆盖）"
                : "未设置 · 将通过 Windows DPAPI 加密保存";
            _keyStatusBlock.Foreground = dto.HasApiKey ? GlassTheme.AccentGreen : GlassTheme.TextTertiary;

            if (!_enrollingActive) {
                if (dto.Enrolled) {
                    _enrollBadge.Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x22, 0x1A, 0x7A, 0x39));
                    _enrollBadgeText.Foreground = GlassTheme.AccentGreen;
                    _enrollBadgeText.Text = "已录入 " + dto.EnrolledCount + " 遍专属模板";
                    _enrollPromptBlock.Text = "已完成 3 遍校准 · 专属声学匹配已生效";
                    _enrollStepLabel.Text = "流式唤醒自检 " + dto.KwsSelfCheckHits + "/3 · 专属匹配阈值 " + dto.DtwThreshold.ToString("0.00");
                    _btnStartEnroll.Content = "重新校准";
                    _btnRetryPass.Visibility = Visibility.Collapsed;
                    SetProgressFill(3, true);
                } else {
                    _enrollBadge.Background = GlassTheme.BgBadgeBlue;
                    _enrollBadgeText.Foreground = GlassTheme.Blue;
                    _enrollBadgeText.Text = "未校准 · 通用唤醒开箱即用";
                    _enrollPromptBlock.Text = "可直接喊「" + _currentWakeWord + "」唤醒；录 3 遍「" + _currentWakeWord + "」可开启个人声线校准";
                    _enrollStepLabel.Text = "点击下方「开始录制」开始 3 遍声音校准";
                    _btnStartEnroll.Content = "开始录制";
                    _btnRetryPass.Visibility = Visibility.Collapsed;
                    SetProgressFill(0, false);
                }
            }
        }

        internal void ApplyEnrollStatus(EnrollStatusDto dto) {
            if (dto == null) return;
            _enrollingActive = dto.Active;
            _enrollPromptBlock.Text = string.IsNullOrWhiteSpace(dto.Hint) ? ("请自然说出「" + _currentWakeWord + "」") : dto.Hint;
            if (dto.Active) {
                if (!_animTimer.IsEnabled) _animTimer.Start();
                _enrollBadge.Background = GlassTheme.BgBadgeBlue;
                _enrollBadgeText.Foreground = GlassTheme.Blue;
                _enrollBadgeText.Text = string.Format("录制中 · 第 {0}/{1} 遍", dto.Step, dto.Total);
                _enrollStepLabel.Text = string.Format("第 {0} / {1} 遍（说完停顿半秒自动保存）", dto.Step, dto.Total);
                _enrollStepLabel.Foreground = dto.Ok ? GlassTheme.TextSecondary : GlassTheme.AccentAmber;
                _btnStartEnroll.Content = "重新开始";
                _btnRetryPass.Visibility = Visibility.Visible;
                SetProgressFill(Math.Max(0, dto.Step - 1), false);
            } else if (dto.Completed) {
                _enrollBadge.Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x22, 0x1A, 0x7A, 0x39));
                _enrollBadgeText.Foreground = GlassTheme.AccentGreen;
                _enrollBadgeText.Text = "已完成 3 遍校准";
                _enrollStepLabel.Text = string.Format("专属声学匹配已生效 · 麦克风自动校准完成（自检 {0}/3）", dto.KwsHits);
                _enrollStepLabel.Foreground = GlassTheme.AccentGreen;
                _btnStartEnroll.Content = "重新校准";
                _btnRetryPass.Visibility = Visibility.Collapsed;
                SetProgressFill(3, true);
            } else {
                _btnStartEnroll.Content = "开始录制";
                _btnRetryPass.Visibility = Visibility.Collapsed;
                SetProgressFill(0, false);
            }
        }

        internal void ApplyCloudModels(CloudModelsDto dto) {
            if (dto == null) return;
            if (dto.Ok) {
                string prev = (_modelCombo.Text ?? "").Trim();
                _modelCombo.Items.Clear();
                foreach (var m in dto.Models) {
                    _modelCombo.Items.Add(m);
                }
                if (!string.IsNullOrEmpty(prev)) {
                    _modelCombo.Text = prev;
                } else if (dto.Models.Count > 0) {
                    _modelCombo.SelectedIndex = 0;
                }
                _cloudStatusBlock.Foreground = GlassTheme.AccentGreen;
                _cloudStatusBlock.Text = "已拉取 " + dto.Models.Count + " 个可用模型";
            } else {
                _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                _cloudStatusBlock.Text = dto.Error;
            }
        }

        internal void ApplyCloudTest(CloudTestDto dto) {
            if (dto == null) return;
            _cloudStatusBlock.Foreground = dto.Ok ? GlassTheme.AccentGreen : GlassTheme.AccentAmber;
            _cloudStatusBlock.Text = dto.Ok
                ? string.Format("连接成功：{0}（{1} ms）", dto.Model, dto.LatencyMs)
                : ("测试失败：" + dto.Message);
        }

        internal void ApplyLevels(double[] bars) {
            if (bars == null || bars.Length != 7) return;
            for (int i = 0; i < 7; i++) {
                _barTargets[i] = Math.Max(0.12, Math.Min(1.0, bars[i]));
            }
        }

        private void SetProgressFill(int filledCount, bool completedGreen) {
            var activeBrush = completedGreen ? GlassTheme.AccentGreen : GlassTheme.Blue;
            var idleBrush = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x22, 0x00, 0x71, 0xE3));
            for (int i = 0; i < 3; i++) {
                _progressSegs[i].Background = (i < filledCount) ? activeBrush : idleBrush;
            }
        }

        private void OnAnimTick(object sender, EventArgs e) {
            if (_enrollPanel.Visibility != Visibility.Visible) return;
            _animPhase += 0.22;
            for (int i = 0; i < 7; i++) {
                double baseTarget = _enrollingActive ? _barTargets[i] : (0.14 + 0.08 * Math.Sin(_animPhase + i * 0.6));
                double gentle = 0.05 * Math.Sin(_animPhase + i * 0.7);
                double target = Math.Max(0.12, Math.Min(1.0, baseTarget + gentle));
                _barCurrent[i] = _barCurrent[i] * 0.65 + target * 0.35;
                _enrollWaveBars[i].Height = 6.0 + _barCurrent[i] * 26.0;
            }
        }

        private void ReadLocalCodexConfig() {
            try {
                string cfgPath = Path.Combine(
                    Environment.GetFolderPath(Environment.SpecialFolder.UserProfile),
                    ".codex",
                    "config.toml");
                if (!File.Exists(cfgPath)) {
                    _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                    _cloudStatusBlock.Text = "未找到本机 ~/.codex/config.toml";
                    return;
                }
                string text = File.ReadAllText(cfgPath);
                string topModel = ExtractTomlStr(text, "model");
                string provider = ExtractTomlStr(text, "model_provider");
                string sectionText = text;
                if (!string.IsNullOrEmpty(provider)) {
                    var secMatch = Regex.Match(
                        text,
                        @"\[model_providers\." + Regex.Escape(provider) + @"\]([\s\S]*?)(\r?\n\[|\z)");
                    if (secMatch.Success) sectionText = secMatch.Groups[1].Value;
                }
                string baseUrl = ExtractTomlStr(sectionText, "base_url");
                string wireApi = ExtractTomlStr(sectionText, "wire_api");
                string token = ExtractTomlStr(sectionText, "experimental_bearer_token");

                SetEngineMode(true);
                if (!string.IsNullOrEmpty(baseUrl)) _urlBox.Text = baseUrl;
                if (!string.IsNullOrEmpty(topModel)) _modelCombo.Text = topModel;
                if (!string.IsNullOrEmpty(wireApi)) {
                    SelectComboByVal(_wireCombo, wireApi.IndexOf("chat", StringComparison.OrdinalIgnoreCase) >= 0 ? "chat_completions" : "responses");
                }
                if (!string.IsNullOrEmpty(token)) {
                    _keyBox.Password = token;
                    _keyStatusBlock.Text = "已填入本机 Codex 凭证，点击「保存并生效」后将 DPAPI 加密落盘";
                    _keyStatusBlock.Foreground = GlassTheme.Blue;
                }
                _cloudStatusBlock.Foreground = GlassTheme.AccentGreen;
                _cloudStatusBlock.Text = "已读取本机 Codex 配置（尚未保存，请按需点「测试连接」或「保存并生效」）";
                UiLogger.Info("Settings", "Loaded local Codex config dynamically (values redacted)");
            } catch (Exception ex) {
                UiLogger.Error("Settings", "ReadLocalCodexConfig failed", ex);
                _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                _cloudStatusBlock.Text = "读取本机 Codex 配置失败：" + ex.Message;
            }
        }

        private static string ExtractTomlStr(string text, string key) {
            var m = Regex.Match(text, @"^\s*" + Regex.Escape(key) + @"\s*=\s*""([^""]+)""", RegexOptions.Multiline);
            return m.Success ? m.Groups[1].Value.Trim() : "";
        }

        private static void ShowNotSent(TextBlock status, string what) {
            if (status == null) return;
            status.Foreground = GlassTheme.AccentRed;
            status.Text = what + "：小冰后台没有连上，请过几秒再试";
        }

        private void SaveCloudSettings() {
            string backend = _isCloudMode ? "cloud_api" : "local_qwen3_0.6b";
            string wire = SelectedComboVal(_wireCombo, "responses");
            string url = (_urlBox.Text ?? "").Trim();
            string model = (_modelCombo.Text ?? "").Trim();
            string effort = SelectedComboVal(_effortCombo, "none");
            string key = _keyBox.Password;

            if (_isCloudMode) {
                if (string.IsNullOrEmpty(url)) {
                    _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                    _cloudStatusBlock.Text = "请填写云端 API URL";
                    return;
                }
                if (string.IsNullOrEmpty(model)) {
                    _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                    _cloudStatusBlock.Text = "请选择或填写模型名称";
                    return;
                }
                if (string.IsNullOrWhiteSpace(key) && !_hasSavedKey) {
                    _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                    _cloudStatusBlock.Text = "首次启用云端接口请填写 API Key";
                    return;
                }
            }

            string asrProblem = AsrProblem();
            if (asrProblem != null) {
                _cloudStatusBlock.Foreground = GlassTheme.AccentAmber;
                _cloudStatusBlock.Text = asrProblem;
                return;
            }

            string hotkey = SelectedComboVal(_hotkeyCombo, _currentWakeHotkey);
            if (_ipc == null || !_ipc.SendUpdateSettings(backend, wire, url, model, effort, string.IsNullOrWhiteSpace(key) ? null : key, hotkey, _currentContinuousListenSec, CurrentAsr())) {
                // What was typed stays in the boxes for the next try.
                ShowNotSent(_cloudStatusBlock, "保存失败");
                return;
            }
            _currentWakeHotkey = hotkey;
            UpdateHotkeySubtitle(hotkey);
            ApplyHotkeyAndShowResult(hotkey);
            _keyBox.Clear();
            _asrKeyBox.Clear();
            _cloudStatusBlock.Foreground = GlassTheme.AccentGreen;
            _cloudStatusBlock.Text = _isCloudMode
                ? "已保存：意图理解用云端接口"
                : "已保存：意图理解用本机离线（Qwen3-0.6B）";
            _cloudStatusBlock.Text += _asrCloud ? "，识别优先用云端" : "，识别在本机";
            UiLogger.Info("Settings", "Saved settings backend=" + backend + " wire=" + wire + " effort=" + effort + " wake_hotkey=" + hotkey);
        }

        internal void ApplyHotkeyResultFeedback(HotkeyApplyResult res) {
            if (res == null || _hotkeyStatusBlock == null) return;
            if (res.Ok) {
                _hotkeyStatusBlock.Foreground = GlassTheme.AccentGreen;
                _hotkeyStatusBlock.Text = res.Message + " · 已保存配置";
            } else {
                _hotkeyStatusBlock.Foreground = GlassTheme.AccentRed;
                _hotkeyStatusBlock.Text = "冲突/注册失败：" + res.Message;
            }
        }

        private void ApplyHotkeyAndShowResult(string hotkey) {
            var cb = WakeHotkeyChangeRequested;
            if (cb != null) {
                ApplyHotkeyResultFeedback(cb(hotkey));
            }
        }

        internal void SyncCoreStateForEnroll(string coreState) {
            if (_enrollingActive && !string.Equals(coreState, "enrolling", StringComparison.OrdinalIgnoreCase)) {
                _enrollingActive = false;
                _btnStartEnroll.Content = "开始录制";
                _btnRetryPass.Visibility = Visibility.Collapsed;
            }
            if (_cmdEnrollActive && !string.Equals(coreState, "enrolling", StringComparison.OrdinalIgnoreCase)) {
                ResetCmdEnrollVisualState();
            }
        }

        /// <summary>Everything but the keys, which stay as they were saved. False when it did not reach the core.</summary>
        private bool SendCurrentSettings(string hotkey, int continuousSec) {
            return _ipc != null && _ipc.SendUpdateSettings(
                _isCloudMode ? "cloud_api" : "local_qwen3_0.6b", SelectedComboVal(_wireCombo, "responses"), (_urlBox.Text ?? "").Trim(),
                (_modelCombo.Text ?? "").Trim(), SelectedComboVal(_effortCombo, "none"), null, hotkey, continuousSec);
        }

        private void SaveHotkeySetting() {
            string hotkey = SelectedComboVal(_hotkeyCombo, "ctrl_alt_space");
            if (!SendCurrentSettings(hotkey, _currentContinuousListenSec)) {
                ShowNotSent(_hotkeyStatusBlock, "保存失败");
                return;
            }
            _currentWakeHotkey = hotkey;
            UpdateHotkeySubtitle(hotkey);
            ApplyHotkeyAndShowResult(hotkey);
            UiLogger.Info("Settings", "Applied wake_hotkey=" + hotkey);
        }

        private void UpdateHotkeySubtitle(string mode) {
            string label = FormatHotkeyDisplay(mode);
            if (_headerSubtitle != null) {
                string compact = string.Equals(mode, "alt_shift_space", StringComparison.OrdinalIgnoreCase)
                    ? "Alt+Shift+Space"
                    : (string.Equals(mode, "f9", StringComparison.OrdinalIgnoreCase)
                        ? "F9"
                        : (string.Equals(mode, "disabled", StringComparison.OrdinalIgnoreCase)
                            ? "仅语音唤醒"
                            : "Ctrl+Alt+Space"));
                _headerSubtitle.Text = "「" + _currentWakeWord + "」 · " + compact;
            }
            if (_hotkeyStatusBlock != null) {
                _hotkeyStatusBlock.Foreground = GlassTheme.TextTertiary;
                _hotkeyStatusBlock.Text = "当前设置：" + label + " · 卡片浮窗默认不抢占焦点";
            }
        }

        internal static string FormatHotkeyDisplay(string mode) {
            if (string.Equals(mode, "alt_shift_space", StringComparison.OrdinalIgnoreCase)) return "Alt + Shift + Space";
            if (string.Equals(mode, "f9", StringComparison.OrdinalIgnoreCase)) return "F9";
            if (string.Equals(mode, "disabled", StringComparison.OrdinalIgnoreCase)) return "仅语音唤醒（已关闭快捷键）";
            return "Ctrl + Alt + Space";
        }

        private void CloseWindowCleanly() {
            if (_enrollingActive && _ipc != null) {
                _ipc.SendCommand("enroll_cancel");
                _enrollingActive = false;
            }
            if (_cmdEnrollActive && _ipc != null) {
                _ipc.SendCancelCmdEnroll();
                _cmdEnrollActive = false;
            }
            Hide();
            if (_ipc != null) _ipc.SendSettingsVisibility(false);
        }

        internal void HideFromVoice() {
            if (!_enrollingActive && !_cmdEnrollActive && IsVisible) {
                CloseWindowCleanly();
                UiLogger.Info("Settings", "SettingsWindow hidden by voice command");
            }
        }

        internal void ShowAndFocus(string tab) {
            SelectTab(tab);
            if (!IsVisible) Show();
            if (WindowState == WindowState.Minimized) WindowState = WindowState.Normal;

            if (_hwnd == IntPtr.Zero) {
                _hwnd = new WindowInteropHelper(this).Handle;
            }
            if (_hwnd != IntPtr.Zero) {
                GlassTheme.ApplyFrostedGlass(_hwnd, false);
                ShowWindow(_hwnd, 9); // SW_RESTORE
            }

            // Guarantee foreground promotion over Chrome / Orca / Explorer
            Topmost = true;
            Activate();
            bool fgOk = false;
            if (_hwnd != IntPtr.Zero) {
                IntPtr curFg = GetForegroundWindow();
                uint curThread = GetCurrentThreadId();
                uint dummyPid;
                uint fgThread = (curFg != IntPtr.Zero) ? GetWindowThreadProcessId(curFg, out dummyPid) : 0;
                bool attached = false;
                if (fgThread != 0 && fgThread != curThread) {
                    attached = AttachThreadInput(fgThread, curThread, true);
                }
                BringWindowToTop(_hwnd);
                fgOk = SetForegroundWindow(_hwnd);
                if (attached) {
                    AttachThreadInput(fgThread, curThread, false);
                }
            }
            Focus();

            var untop = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(180) };
            untop.Tick += (s, e) => {
                untop.Stop();
                Topmost = false;
            };
            untop.Start();

            UiLogger.Info("Settings", "SettingsWindow opened & focused tab=" + tab + " hwnd=0x" + _hwnd.ToString("X") + " fgOk=" + fgOk);
            if (_ipc != null) {
                _ipc.SendSettingsVisibility(true);
                _ipc.SendCommand("get_settings");
                _ipc.SendGetCmdEnrollStatus();
            }
        }

        internal void ScrollEnrollToCmdSectionForShot() {
            if (_enrollScrollViewer != null) {
                UpdateLayout();
                _enrollScrollViewer.ScrollToVerticalOffset(220.0);
                UpdateLayout();
            }
        }

        // Demo helper for 150% DPI screenshot verification (strictly sanitized placeholder values)
        internal void ApplyDemoCloudForm() {
            SelectTab("cloud");
            SetEngineMode(true);
            SelectComboByVal(_wireCombo, "responses");
            _urlBox.Text = "https://api.example.com/v1";
            _keyBox.Password = "placeholder-demo-token";
            _keyStatusBlock.Text = "已安全加密保存（Windows DPAPI）";
            _keyStatusBlock.Foreground = GlassTheme.AccentGreen;
            _modelCombo.Items.Clear();
            _modelCombo.Items.Add("gpt-6.2-sol");
            _modelCombo.Items.Add("gpt-5.6-luna");
            _modelCombo.SelectedIndex = 0;
            SelectComboByVal(_effortCombo, "none");
            _cloudStatusBlock.Foreground = GlassTheme.AccentGreen;
            _cloudStatusBlock.Text = "连接成功：gpt-6.2-sol（412 ms）";
        }

        internal void CaptureScreenshot(string pngPath) {
            UpdateLayout();
            var src = PresentationSource.FromVisual(this);
            double scaleX = 1.0, scaleY = 1.0;
            if (src != null && src.CompositionTarget != null) {
                scaleX = src.CompositionTarget.TransformToDevice.M11;
                scaleY = src.CompositionTarget.TransformToDevice.M22;
            }
            int pad = 16;
            int px = Math.Max(0, (int)Math.Round((Left - pad) * scaleX));
            int py = Math.Max(0, (int)Math.Round((Top - pad) * scaleY));
            int pw = Math.Max(10, (int)Math.Round((ActualWidth + pad * 2) * scaleX));
            int ph = Math.Max(10, (int)Math.Round((ActualHeight + pad * 2) * scaleY));

            using (var bmp = new Bitmap(pw, ph, System.Drawing.Imaging.PixelFormat.Format32bppArgb)) {
                using (var g = Graphics.FromImage(bmp)) {
                    g.CopyFromScreen(px, py, 0, 0, new System.Drawing.Size(pw, ph), CopyPixelOperation.SourceCopy);
                }
                Directory.CreateDirectory(Path.GetDirectoryName(pngPath));
                bmp.Save(pngPath, ImageFormat.Png);
            }
        }
    }
}
