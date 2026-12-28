using System;
using System.Collections.Generic;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;
using System.Windows.Shapes;
using System.Windows.Threading;

namespace OrcaVoiceV5 {
    internal sealed class HotkeyApplyResult {
        public bool Ok;
        public int ErrorCode;
        public string Mode;
        public string Message;
    }

    /// <summary>
    /// v6.0 Thin WPF Floating Overlay Shell (split with BubbleNeedsYouView.cs & BubbleCaptionBar.cs):
    /// - ZERO global RegisterHotKey(VK_ESCAPE): never hijacks Esc from Chrome/Orca/IDE!
    /// - Monotonic epoch guard drops out-of-order state snapshots.
    /// - 150ms debounced manual draft edit sync to Core (voice "发送" always sends edited text).
    /// - Objective Win32 WeType probe -> Green / Amber(Local SenseVoiceSmall) / Red three-state pill.
    /// - Multi-monitor positioning on active foreground window's screen.
    /// </summary>
    internal sealed partial class BubbleWindow : Window {
        private const int WM_HOTKEY = 0x0312;
        private const int WM_MOUSEACTIVATE = 0x0021;
        private const int MA_NOACTIVATE = 3;
        private const int HOTKEY_WAKE = 9001;
        private const uint MOD_ALT = 0x0001;
        private const uint MOD_CONTROL = 0x0002;
        private const uint MOD_SHIFT = 0x0004;
        private const uint MOD_NOREPEAT = 0x4000;
        private const uint VK_SPACE = 0x20;
        private const uint VK_F9 = 0x78;

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

        [DllImport("user32.dll")]
        private static extern bool UnregisterHotKey(IntPtr hWnd, int id);

        [DllImport("user32.dll")]
        internal static extern IntPtr GetForegroundWindow();

        [DllImport("user32.dll")]
        internal static extern bool SetForegroundWindow(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool BringWindowToTop(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

        [DllImport("user32.dll")]
        private static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint processId);

        [DllImport("user32.dll")]
        private static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach);

        [DllImport("kernel32.dll")]
        private static extern uint GetCurrentThreadId();

        [DllImport("user32.dll")]
        private static extern bool IsWindow(IntPtr hWnd);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        internal static extern int GetClassName(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        internal static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);

        private readonly CoreIpcClient _ipc;
        private readonly WeTypeController _weType;
        private IntPtr _hwnd = IntPtr.Zero;
        private IntPtr _prevForeground = IntPtr.Zero;
        private bool _noActivateMode = true;
        private bool _focusWasActivated = false;
        private string _wakeHotkeyMode = "ctrl_alt_space";
        private bool _wakeHotkeyRegistered = false;
        private StateDto _current = new StateDto();
        private ulong _activeListeningEpoch = 0;
        private string _lastBotSignature = "";
        private string _lastPaletteSignature = "";
        private bool _fallbackAsrActive = false;

        internal bool IsNoActivateActive { get { return _noActivateMode; } }
        internal IntPtr WindowHandle { get { return _hwnd; } }
        internal bool IsDictationBoxFocused { get { return _dictationTextBox != null && _dictationTextBox.IsKeyboardFocused; } }
        internal StateDto CurrentState { get { return _current; } }

        private readonly DispatcherTimer _captionFadeTimer;
        private readonly DispatcherTimer _pulseTimer;
        private readonly DispatcherTimer _draftSyncTimer;
        private bool _suppressDraftSync = false;
        private Button _pulsedButton = null;
        private System.Windows.Media.Brush _pulsedOrigBg = null;
        private System.Windows.Media.Brush _pulsedOrigBorder = null;
        private readonly Dictionary<int, Button> _paletteButtons = new Dictionary<int, Button>();
        private readonly Dictionary<int, Button> _chooseBotButtons = new Dictionary<int, Button>();
        private readonly Dictionary<int, Button> _nyOptionButtons = new Dictionary<int, Button>();

        private readonly DispatcherTimer _stabilizeTimer;
        private DateTime _releaseAtUtc = DateTime.MinValue;
        private DateTime _lastDictationEditUtc = DateTime.MinValue;
        private bool _waitingForStableText = false;
        private ulong _waitingEpoch = 0;
        private bool _suppressDictationEvents = false;

        // Visual containers
        private readonly Border _outerBorder;
        private readonly StackPanel _contentStack;

        // 1..5 Core panels (built in BubblePanels.cs)
        private StackPanel _listeningPanel;
        private Grid _listenBotRow;
        private Border _listenBotBadge;
        private TextBlock _listenBotName;
        private TextBlock _listenBotLoc;
        private Border _listenWetypePill;
        private TextBlock _listenWetypePillText;
        private readonly Border[] _waveBars = new Border[7];
        private TextBox _dictationTextBox;
        private TextBlock _dictationPlaceholder;
        private TextBlock _listenHintBlock;
        private readonly DispatcherTimer _weTypeFocusSettleTimer;
        private ulong _pendingWeTypeEpoch = 0;
        private bool _pendingWeTypeWaitHot = false;
        private TextBox _pendingWeTypeTargetBox = null;

        private Grid _processingPanel;
        private readonly Ellipse[] _dots = new Ellipse[3];
        private TextBlock _procLabel;
        private Button _procCloseBtn;

        private Border _previewCardBorder;
        private Border _previewBotBadge;
        private TextBlock _previewBotNameBlock;
        private TextBlock _previewBotLocBlock;
        private Border _previewWarnBanner;
        private TextBlock _previewWarnText;
        private TextBox _previewEditBox;
        private VoiceCaptionBar _previewCaptionBar;
        private Button _previewSendBtn;
        private Button _previewSendAmberBtn;

        private StackPanel _choosingPanel;
        private Border _choosingPendingCard;
        private TextBlock _choosingPendingBlock;
        private Border _choosingRetryBanner;
        private TextBlock _choosingRetryText;
        private TextBlock _choosingHeaderBlock;
        private Button _chooseRetryBtn;
        private StackPanel _botRowsStack;
        private VoiceCaptionBar _chooseCaptionBar;

        private Grid _toastPanel;
        private TextBlock _toastLabel;
        private Button _toastOpenBtn;

        // 6 & 7. Needs-You panels (built in BubbleNeedsYouView.cs)
        private StackPanel _needsYouPanel;
        private Border _nyBotBadge;
        private TextBlock _nyBotNameBlock;
        private TextBlock _nyHostBlock;
        private TextBlock _nyProgressBlock;
        private Button _nyPrevBtn;
        private Button _nyNextBtn;
        private Border _nyOfflineBanner;
        private TextBlock _nyOfflineText;
        private TextBlock _nyTitleBlock;
        private ScrollViewer _nyScrollViewer;
        private StackPanel _nyMarkdownStack;
        private StackPanel _nyDecisionsStack;
        private StackPanel _nyOptionsStack;
        private Border _nyCustomDictationCard;
        private TextBox _nyCustomTextBox;
        private TextBlock _nyCustomPlaceholder;
        private VoiceCaptionBar _nyCaptionBar;

        private StackPanel _nyConfirmPanel;
        private Border _nyConfBotBadge;
        private TextBlock _nyConfBotName;
        private TextBlock _nyConfMeta;
        private Border _nyConfWarnBanner;
        private TextBlock _nyConfWarnText;
        private TextBlock _nyConfPrompt;
        private TextBox _nyConfEditBox;
        private Button _nyConfSendBtn;
        private Button _nyConfSendAmberBtn;
        private VoiceCaptionBar _nyConfCaptionBar;

        // 8. Stage-1 Wake Command Palette panel (built in BubblePanels.cs)
        private StackPanel _commandPalettePanel;
        private TextBlock _palTitle;
        private StackPanel _paletteBotsStack;
        private VoiceCaptionBar _palCaptionBar;

        // High-risk amber banner pulse + Gate 4 visual row click verification hook (v6.0.1 Bug 4)
        private Border _pulsedWarnBanner;
        private System.Windows.Media.Brush _pulsedWarnOrigBg;
        private System.Windows.Media.Brush _pulsedWarnOrigBorder;
        internal Action<int> TestBotSelectHook;
        internal Action<int> TestBotOpenHook;

        // Animation timer (30fps)
        private readonly DispatcherTimer _animTimer;
        private double _animPhase = 0;
        private readonly double[] _barTargets = new double[] { 0.22, 0.45, 0.72, 0.85, 0.68, 0.42, 0.24 };
        private readonly double[] _barCurrent = new double[] { 0.14, 0.14, 0.14, 0.14, 0.14, 0.14, 0.14 };

        internal BubbleWindow(CoreIpcClient ipc, WeTypeController weType) {
            _ipc = ipc;
            _weType = weType;
            Title = "小冰小冰";
            Width = 392;
            SizeToContent = SizeToContent.Height;
            GlassTheme.ConfigureGlassWindow(this);

            _outerBorder = new Border {
                Background = GlassTheme.BgBubble,
                BorderBrush = GlassTheme.BorderHairline,
                BorderThickness = new Thickness(0),
                CornerRadius = new CornerRadius(10),
                Padding = new Thickness(15, 13, 15, 13)
            };
            _contentStack = new StackPanel { Orientation = Orientation.Vertical };
            _outerBorder.Child = _contentStack;
            Content = _outerBorder;

            BuildCorePanels();
            BuildNeedsYouPanels();
            BuildCommandPalettePanel();
            BuildReadingOrcaPanel();
            BuildDraftPanel();

            // Timers
            _animTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(33) };
            _animTimer.Tick += OnAnimTick;

            _stabilizeTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(60) };
            _stabilizeTimer.Tick += OnStabilizeTick;

            _captionFadeTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(2600) };
            _captionFadeTimer.Tick += (s, e) => {
                _captionFadeTimer.Stop();
                ResetAllCaptionBarsToDefault();
            };

            _pulseTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(240) };
            _pulseTimer.Tick += (s, e) => {
                _pulseTimer.Stop();
                ClearOptionPulse();
            };

            _draftSyncTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(150) };
            _draftSyncTimer.Tick += OnDraftSyncTick;

            _weTypeFocusSettleTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(90) };
            _weTypeFocusSettleTimer.Tick += OnWeTypeFocusSettleTick;

            if (_weType != null) {
                _weType.WatchdogExpired += ep => Dispatcher.BeginInvoke(new Action(() => BeginStabilizeAndCommit(ep, "watchdog_45s")));
                _weType.ProbeCompleted += (ep, status, reason) => Dispatcher.BeginInvoke(new Action(() => OnWeTypeProbeCompleted(ep, status, reason)));
            }

            // Local-only Esc handler (active ONLY when focus is inside our own window — ZERO global Esc hijack!)
            PreviewKeyDown += (s, e) => {
                if (e.Key == Key.Escape && Visibility == Visibility.Visible) {
                    e.Handled = true;
                    OnCloseClicked("local_window_esc");
                }
            };

            SourceInitialized += OnSourceInitialized;
            SizeChanged += (s, e) => PositionBubble();
        }

        private void OnSourceInitialized(object sender, EventArgs e) {
            _hwnd = new WindowInteropHelper(this).Handle;
            var src = HwndSource.FromHwnd(_hwnd);
            if (src != null) {
                if (src.CompositionTarget != null) {
                    src.CompositionTarget.BackgroundColor = Colors.Transparent;
                }
                src.AddHook(WndProc);
            }
            GlassTheme.ApplyFrostedGlass(_hwnd, true);
            GlassTheme.SetNoActivateStyle(_hwnd, _noActivateMode);
            ApplyWakeHotkey(_wakeHotkeyMode);
            PositionBubble();
        }

        private void SetNoActivateMode(bool noActivate) {
            _noActivateMode = noActivate;
            if (_hwnd != IntPtr.Zero) {
                GlassTheme.SetNoActivateStyle(_hwnd, noActivate);
            }
        }

        private void ScheduleDraftSync() {
            if (_suppressDraftSync) return;
            _draftSyncTimer.Stop();
            _draftSyncTimer.Start();
        }

        private void OnDraftSyncTick(object sender, EventArgs e) {
            _draftSyncTimer.Stop();
            if (_ipc == null || _current == null) return;
            if (_current.State == "preview_confirm") {
                _ipc.SendUpdateDraftText(_previewEditBox.Text ?? "", _current.Epoch);
            } else if (_current.State == "preview_wechat_draft") {
                _ipc.SendUpdateDraftText(_draftBox.Text ?? "", _current.Epoch);
            } else if (_current.State == "confirming_needs_you_reply") {
                _ipc.SendUpdateDraftText(_nyConfEditBox.Text ?? "", _current.Epoch);
            }
        }

        private IntPtr WndProc(IntPtr hwnd, int msg, IntPtr wParam, IntPtr lParam, ref bool handled) {
            if (msg == WM_MOUSEACTIVATE && _noActivateMode) {
                handled = true;
                return new IntPtr(MA_NOACTIVATE);
            }
            if (msg == WM_HOTKEY) {
                int id = wParam.ToInt32();
                if (id == HOTKEY_WAKE) {
                    UiLogger.Info("Hotkey", "Wake hotkey pressed mode=" + _wakeHotkeyMode);
                    CapturePreviousForegroundIfHidden();
                    if (_ipc != null) _ipc.SendCommand("wake_hotkey");
                    handled = true;
                }
            }
            return IntPtr.Zero;
        }

        private void OnDictationTextChanged(object sender, TextChangedEventArgs e) {
            bool isNyCustom = (_current.State == "listening_needs_you_custom");
            string txt = isNyCustom ? (_nyCustomTextBox.Text ?? "") : (_dictationTextBox.Text ?? "");
            if (isNyCustom) {
                _nyCustomPlaceholder.Visibility = string.IsNullOrEmpty(txt) ? Visibility.Visible : Visibility.Collapsed;
            } else {
                _dictationPlaceholder.Visibility = string.IsNullOrEmpty(txt) ? Visibility.Visible : Visibility.Collapsed;
            }
            if (_suppressDictationEvents) return;

            _lastDictationEditUtc = DateTime.UtcNow;
            if (_ipc != null && (_current.State == "listening" || _current.State == "listening_needs_you_custom")) {
                _ipc.SendWetypePartial(txt, _current.Epoch);
                int trimmedLen = txt.Trim().Length;
                if (trimmedLen > 0) {
                    _ipc.SendWetypeProgress(trimmedLen, _current.Epoch);
                }
            }
        }

        private void TriggerManualFinishListening() {
            if (_current.State != "listening" && _current.State != "listening_needs_you_custom") return;
            ulong ep = _current.Epoch;
            UiLogger.Info("UI", "Manual finish listening clicked, epoch=" + ep + " fallbackAsr=" + _fallbackAsrActive);
            if (_ipc != null) _ipc.SendManualFinishListening(ep);
            if (_fallbackAsrActive) {
                _listenHintBlock.Text = "正在本机识别语音内容...";
                return;
            }
            BeginStabilizeAndCommit(ep, "manual_finish");
        }

        internal void OnReleaseWetypeRequested(ReleaseWetypeDto dto) {
            if (dto == null) return;
            UiLogger.Info("WeType", "Core requested release_wetype epoch=" + dto.Epoch + " reason=" + dto.Reason);
            _weTypeFocusSettleTimer.Stop();
            if (dto.Reason == "no_speech_12s_timeout" || dto.Reason == "needs_you_custom_12s_timeout" || dto.Reason == "watchdog_wetype_final_3s") {
                _stabilizeTimer.Stop();
                _waitingForStableText = false;
                if (_weType != null) _weType.ReleaseHold(dto.Reason);
                return;
            }
            if (dto.Reason != null && dto.Reason.StartsWith("kws_fast_")) {
                _stabilizeTimer.Stop();
                _waitingForStableText = false;
                if (_weType != null) _weType.ReleaseHold(dto.Reason);
                return;
            }
            if (_fallbackAsrActive) {
                if (_weType != null) _weType.ReleaseHold(dto.Reason);
                return;
            }
            BeginStabilizeAndCommit(dto.Epoch, dto.Reason);
        }

        private void BeginStabilizeAndCommit(ulong epoch, string reason) {
            if (_waitingForStableText && _waitingEpoch == epoch) return;
            if (_weType != null) _weType.ReleaseHold(reason);
            _waitingForStableText = true;
            _waitingEpoch = epoch;
            _releaseAtUtc = DateTime.UtcNow;
            _lastDictationEditUtc = DateTime.UtcNow;
            _listenHintBlock.Text = "正在等待语音文字上屏...";
            _stabilizeTimer.Start();
        }

        private void OnStabilizeTick(object sender, EventArgs e) {
            if (!_waitingForStableText) {
                _stabilizeTimer.Stop();
                return;
            }
            var now = DateTime.UtcNow;
            double sinceRelease = (now - _releaseAtUtc).TotalMilliseconds;
            double sinceLastEdit = (now - _lastDictationEditUtc).TotalMilliseconds;
            bool isNyCustom = (_current.State == "listening_needs_you_custom");
            string txt = (isNyCustom ? (_nyCustomTextBox.Text ?? "") : (_dictationTextBox.Text ?? "")).Trim();

            bool ready = (!string.IsNullOrEmpty(txt) && sinceRelease >= 380 && sinceLastEdit >= 320)
                         || (sinceRelease >= 1600);
            if (!ready) return;

            _stabilizeTimer.Stop();
            _waitingForStableText = false;
            ulong ep = _waitingEpoch;
            UiLogger.Info("WeType", "Dictation stabilized (" + (int)sinceRelease + "ms): len=" + txt.Length + " epoch=" + ep);
            if (_ipc != null) {
                _ipc.SendWetypeFinal(txt, ep);
            }
        }

        private void TriggerConfirmNeedsYouReply() {
            if (_current.State != "confirming_needs_you_reply") return;
            _draftSyncTimer.Stop();
            string body = (_nyConfEditBox.Text ?? "").Trim();
            if (string.IsNullOrEmpty(body)) {
                BubbleUiHelpers.SetCaptionBarDefault(_nyConfCaptionBar, "回复内容为空，请输入内容或点击「重选」");
                return;
            }
            _nyConfSendBtn.IsEnabled = false;
            _nyConfSendAmberBtn.IsEnabled = false;
            if (_ipc != null && _ipc.SendConfirmNeedsYouReply(body, _current.Epoch)) return;
            _nyConfSendBtn.IsEnabled = _nyConfSendAmberBtn.IsEnabled = true;
            BubbleUiHelpers.SetCaptionBarDefault(_nyConfCaptionBar, CoreGone);
        }

        private void TriggerConfirmSend() {
            if (_current.State != "preview_confirm") return;
            _draftSyncTimer.Stop();
            string body = (_previewEditBox.Text ?? "").Trim();
            if (string.IsNullOrEmpty(body)) {
                BubbleUiHelpers.SetCaptionBarDefault(_previewCaptionBar, "正文为空，请先输入内容或点击「重说」");
                return;
            }
            _previewSendBtn.IsEnabled = false;
            _previewSendAmberBtn.IsEnabled = false;
            if (_ipc != null && _ipc.SendConfirmSend(body, _current.Epoch)) return;
            _previewSendBtn.IsEnabled = _previewSendAmberBtn.IsEnabled = true;
            BubbleUiHelpers.SetCaptionBarDefault(_previewCaptionBar, CoreGone);
        }

        private void OnCloseClicked(string reason) {
            UiLogger.Info("UI", "Cancel/Close triggered: " + reason + " epoch=" + _current.Epoch);
            _weTypeFocusSettleTimer.Stop();
            _stabilizeTimer.Stop();
            _draftSyncTimer.Stop();
            _waitingForStableText = false;
            _fallbackAsrActive = false;
            if (_weType != null) _weType.ReleaseHold(reason);
            if (_ipc != null) _ipc.SendCommand("manual_close");
            HideBubbleAndRestoreFocus(reason);
        }

        private void HideBubbleAndRestoreFocus(string reason) {
            _weTypeFocusSettleTimer.Stop();
            _stabilizeTimer.Stop();
            _draftSyncTimer.Stop();
            _waitingForStableText = false;
            _fallbackAsrActive = false;
            _captionFadeTimer.Stop();
            ClearOptionPulse();
            if (_weType != null) _weType.ReleaseHold("hide:" + reason);
            _animTimer.Stop();
            _activeListeningEpoch = 0;
            _lastRenderedNyKey = "";
            bool shouldRestore = _focusWasActivated || (_hwnd != IntPtr.Zero && GetForegroundWindow() == _hwnd);
            _focusWasActivated = false;
            SetNoActivateMode(true);
            if (Visibility != Visibility.Collapsed) {
                Visibility = Visibility.Collapsed;
            }
            if (shouldRestore) {
                RestorePreviousForeground();
            } else {
                _prevForeground = IntPtr.Zero;
            }
        }

        internal void ApplyLevels(double[] bars) {
            if (bars == null || bars.Length != 7) return;
            for (int i = 0; i < 7; i++) {
                _barTargets[i] = Math.Max(0.10, Math.Min(1.0, bars[i]));
            }
        }

        internal void ApplyState(StateDto st) {
            st = st ?? new StateDto();
            string s = st.State ?? "standby";

            // P1 Monotonic epoch guard: discard stale out-of-order packets
            if (_current != null && st.Epoch < _current.Epoch && s != "standby") {
                UiLogger.Warn("UI", "Discarded out-of-order state epoch=" + st.Epoch + " < current=" + _current.Epoch);
                return;
            }

            FollowNumbers(_current, st);
            if (s != "switching_app") _composing = false;
            if (s == "standby" || s == "enrolling") {
                _current = st;
                HideBubbleAndRestoreFocus("state_" + s);
                return;
            }

            bool needsKeyboardFocus = (s == "listening" || s == "listening_needs_you_custom");
            SetNoActivateMode(!needsKeyboardFocus);
            if (needsKeyboardFocus) {
                _focusWasActivated = true;
            }

            bool wasHidden = (Visibility != Visibility.Visible);
            if (wasHidden) {
                CapturePreviousForegroundIfHidden();
                ShowActivated = needsKeyboardFocus;
                Visibility = Visibility.Visible;
                if (_hwnd != IntPtr.Zero) {
                    GlassTheme.ApplyFrostedGlass(_hwnd, true);
                    GlassTheme.SetNoActivateStyle(_hwnd, !needsKeyboardFocus);
                }
            }

            _current = st;
            if (!_animTimer.IsEnabled) _animTimer.Start();

            _listeningPanel.Visibility = Visibility.Collapsed;
            _processingPanel.Visibility = Visibility.Collapsed;
            _previewCardBorder.Visibility = Visibility.Collapsed;
            _choosingPanel.Visibility = Visibility.Collapsed;
            _toastPanel.Visibility = Visibility.Collapsed;
            _needsYouPanel.Visibility = Visibility.Collapsed;
            _nyConfirmPanel.Visibility = Visibility.Collapsed;
            _commandPalettePanel.Visibility = Visibility.Collapsed;
            _readingPanel.Visibility = Visibility.Collapsed;
            _draftPanel.Visibility = Visibility.Collapsed;

            var wa = GlassTheme.GetMonitorWorkAreaDip(this, _prevForeground != IntPtr.Zero ? _prevForeground : GetForegroundWindow());
            if (s == "reviewing_needs_you" || s == "listening_needs_you_custom") {
                Width = Math.Min(740, wa.Width - 64);
                MaxHeight = wa.Height * 0.84;
            } else if (s == "confirming_needs_you_reply") {
                Width = Math.Min(540, wa.Width - 64);
                MaxHeight = wa.Height * 0.72;
            } else if (s == "command_palette") {
                Width = Math.Min(488, wa.Width - 64);
                MaxHeight = wa.Height * 0.78;
            } else if (s == "choosing_bot_to_open") {
                Width = Math.Min(432, wa.Width - 64);
                MaxHeight = wa.Height * 0.76;
            } else if (s == "reading_orca_chat" || IsAppBar(s)) {
                Width = Math.Min(s == "reading_wechat" || s == "reading_browser" ? 640 : 516, wa.Width - 48);
                MaxHeight = wa.Height * (st.Choices.Count > 0 ? 0.6 : 0.35);
            } else if (s == "preview_wechat_draft" || s == "preview_confirm") {
                Width = Math.Min(440, wa.Width - 64);
                MaxHeight = wa.Height * 0.72;
            } else {
                Width = 392;
                MaxHeight = wa.Height * 0.75;
            }

            switch (s) {
                case "command_palette":
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_command_palette");
                    if (_focusWasActivated && _hwnd != IntPtr.Zero && GetForegroundWindow() == _hwnd) {
                        _focusWasActivated = false;
                        RestorePreviousForeground();
                    }
                    _commandPalettePanel.Visibility = Visibility.Visible;
                    if (st.ContinuousMode) {
                        int sec = st.ContinuousTimeoutSec > 0 ? st.ContinuousTimeoutSec : 30;
                        if (_palTitle != null) _palTitle.Text = "小冰小冰 · 连续对话中";
                        BubbleUiHelpers.SetCaptionBarDefault(_palCaptionBar, string.Format("连续对话中（{0}s 无操作自动休眠）· 直接说命令或「关闭」", sec));
                    } else {
                        if (_palTitle != null) _palTitle.Text = "小冰小冰 · 请直接说要做什么";
                        BubbleUiHelpers.SetCaptionBarDefault(_palCaptionBar, "说「需要我的 / 第一个~第六个 / 上 / 下 / 切机器人 / 关闭」");
                    }
                    RebuildPaletteBotsIfChanged(st.Bots);
                    break;

                case "listening":
                    _listeningPanel.Visibility = Visibility.Visible;
                    _listenBotRow.Visibility = Visibility.Visible;
                    if (st.SelectedBot != null) {
                        bool hrL = st.SelectedBot.HighRisk;
                        _listenBotBadge.Background = hrL ? GlassTheme.BgWarn : GlassTheme.BgBadgeBlue;
                        _listenBotName.Foreground = hrL ? GlassTheme.AccentAmber : GlassTheme.Blue;
                        _listenBotName.Text = "发给：" + st.SelectedBot.Name;
                        _listenBotLoc.Text = hrL ? (st.SelectedBot.LocationLabel + " · 生产环境") : st.SelectedBot.LocationLabel;
                        _listenBotLoc.Foreground = hrL ? GlassTheme.AccentAmber : GlassTheme.TextTertiary;
                    } else {
                        _listenBotBadge.Background = GlassTheme.BgBadgeBlue;
                        _listenBotName.Foreground = GlassTheme.Blue;
                        _listenBotName.Text = "小冰语音收音";
                        _listenBotLoc.Text = "";
                    }
                    RenderDictationTarget(st);
                    RenderTextBefore(st);
                    _listenHintBlock.Text = string.IsNullOrWhiteSpace(st.StatusHint)
                        ? "请直接开始说（说完停顿 1.8 秒自动整理）"
                        : st.StatusHint;
                    ApplyDictationChannel(st.DictationChannel, st.DictationChannelNote);

                    if (_activeListeningEpoch != st.Epoch) {
                        _activeListeningEpoch = st.Epoch;
                        _stabilizeTimer.Stop();
                        _waitingForStableText = false;

                        _suppressDictationEvents = true;
                        _dictationTextBox.Text = st.LiveText ?? "";
                        _dictationPlaceholder.Visibility = string.IsNullOrEmpty(_dictationTextBox.Text)
                            ? Visibility.Visible : Visibility.Collapsed;
                        _suppressDictationEvents = false;

                        UpdateLayout();
                        PositionBubble();
                        bool wasHolding = (_weType != null && _weType.IsHolding);
                        if (wasHolding) _weType.ReleaseHold("epoch_rearm");
                        AcquireForegroundForWeType(
                            _dictationTextBox,
                            st.Epoch,
                            st.WetypeActive && _weType != null,
                            !wasHolding && st.WakeViaHotkey,
                            wasHolding ? 160 : 120);
                    }
                    break;

                case "processing":
                case "loading_needs_you":
                case "opening_bot":
                case "switching_app":
                case "sending":
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_" + s);
                    _processingPanel.Visibility = Visibility.Visible;
                    _procLabel.Text = string.IsNullOrWhiteSpace(st.StatusHint)
                        ? (s == "sending" ? "正在发送..."
                            : (s == "opening_bot" ? "正在原地切到主聊天页..."
                                : (s == "loading_needs_you" ? "正在拉取全端待处理任务..." : "正在理解指令...")))
                        : st.StatusHint;
                    // P1: Busy states ALWAYS retain clickable Cancel escape button!
                    _procCloseBtn.Visibility = Visibility.Visible;
                    break;

                case "reading_orca_chat":
                case "reading_wechat":
                case "reading_browser":
                case "reading_screen":
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_reading_orca_chat");
                    if (_focusWasActivated && _hwnd != IntPtr.Zero && GetForegroundWindow() == _hwnd) {
                        RestorePreviousForeground();
                    }
                    _prevForeground = IntPtr.Zero;
                    _focusWasActivated = false;
                    _readingPanel.Visibility = Visibility.Visible;
                    RenderReadingOrcaBar(st);
                    break;

                case "reviewing_needs_you":
                case "listening_needs_you_custom":
                    bool isCustomListen = (s == "listening_needs_you_custom");
                    if (!isCustomListen) {
                        _stabilizeTimer.Stop();
                        _waitingForStableText = false;
                        if (_weType != null) _weType.ReleaseHold("enter_reviewing_needs_you");
                    }
                    _needsYouPanel.Visibility = Visibility.Visible;
                    RenderNeedsYouCard(st, isCustomListen);
                    RenderTextBefore(st);
                    if (isCustomListen && _activeListeningEpoch != st.Epoch) {
                        _activeListeningEpoch = st.Epoch;
                        _stabilizeTimer.Stop();
                        _waitingForStableText = false;
                        _suppressDictationEvents = true;
                        _nyCustomTextBox.Text = st.LiveText ?? "";
                        _nyCustomPlaceholder.Visibility = string.IsNullOrEmpty(_nyCustomTextBox.Text) ? Visibility.Visible : Visibility.Collapsed;
                        _suppressDictationEvents = false;
                        UpdateLayout();
                        PositionBubble();
                        AcquireForegroundForWeType(
                            _nyCustomTextBox,
                            st.Epoch,
                            st.WetypeActive && _weType != null,
                            false,
                            120);
                    }
                    break;

                case "confirming_needs_you_reply":
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_ny_confirm");
                    _nyConfirmPanel.Visibility = Visibility.Visible;
                    RenderNeedsYouConfirmCard(st);
                    break;

                case "preview_confirm":
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_preview_confirm");
                    _previewCardBorder.Visibility = Visibility.Visible;
                    _previewSendBtn.IsEnabled = true;
                    _previewSendAmberBtn.IsEnabled = true;

                    bool hasBot = (st.SelectedBot != null);
                    bool isHighRisk = hasBot && st.SelectedBot.HighRisk;

                    _previewBotNameBlock.Text = hasBot ? st.SelectedBot.Name : "未指定机器人";
                    _previewBotLocBlock.Text = hasBot ? st.SelectedBot.LocationLabel : "请点「换机器人」选择";
                    _previewBotBadge.Background = isHighRisk ? GlassTheme.BgWarn : GlassTheme.BgBadgeBlue;
                    _previewBotNameBlock.Foreground = isHighRisk ? GlassTheme.AccentAmber : GlassTheme.Blue;

                    if (isHighRisk) {
                        _previewWarnBanner.Visibility = Visibility.Visible;
                        _previewWarnText.Text = string.IsNullOrWhiteSpace(st.StatusHint)
                            ? "生产环境 · 需确认后发出"
                            : st.StatusHint;
                        _previewSendBtn.Visibility = Visibility.Collapsed;
                        _previewSendAmberBtn.Visibility = Visibility.Visible;
                    } else {
                        _previewWarnBanner.Visibility = Visibility.Collapsed;
                        _previewSendBtn.Visibility = Visibility.Visible;
                        _previewSendAmberBtn.Visibility = Visibility.Collapsed;
                    }

                    string promptText = string.IsNullOrWhiteSpace(st.PendingPrompt) ? st.LiveText : st.PendingPrompt;
                    if (_previewEditBox.Text != (promptText ?? "") && !_previewEditBox.IsKeyboardFocused) {
                        _suppressDraftSync = true;
                        _previewEditBox.Text = promptText ?? "";
                        _suppressDraftSync = false;
                    }
                    BubbleUiHelpers.SetCaptionBarDefault(_previewCaptionBar, !string.IsNullOrWhiteSpace(st.StatusHint)
                        ? st.StatusHint
                        : (isHighRisk
                            ? "生产环境 · 请说「确认发送 / 继续说 / 重说 / 换机器人 / 关闭」"
                            : "请说「确认发送 / 继续说 / 重说 / 换机器人 / 关闭」或点击"));
                    break;

                case "preview_wechat_draft":
                    RenderDraftCard(st);
                    break;

                case "choosing_bot":
                    _weTypeFocusSettleTimer.Stop();
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_choosing_bot");
                    _choosingPanel.Visibility = Visibility.Visible;
                    _choosingHeaderBlock.Text = "选择发送对象";
                    _chooseRetryBtn.Visibility = Visibility.Visible;
                    string pendingShow = string.IsNullOrWhiteSpace(st.PendingPrompt) ? st.LiveText : st.PendingPrompt;
                    bool emptyRetry = st.RetryPromptOnly || string.IsNullOrWhiteSpace(pendingShow);
                    _choosingPendingCard.Visibility = emptyRetry ? Visibility.Collapsed : Visibility.Visible;
                    _choosingRetryBanner.Visibility = emptyRetry ? Visibility.Visible : Visibility.Collapsed;
                    if (emptyRetry) {
                        _choosingRetryText.Text = string.IsNullOrWhiteSpace(st.StatusHint)
                            ? "未录到内容，说「重说」再次开启语音，或选择机器人"
                            : st.StatusHint;
                    } else {
                        _choosingPendingBlock.Text = pendingShow;
                    }
                    if (!string.IsNullOrWhiteSpace(st.StatusHint)) {
                        BubbleUiHelpers.SetCaptionBarDefault(_chooseCaptionBar, st.StatusHint);
                    }
                    RebuildBotRowsIfChanged(st.Bots, false);
                    break;

                case "choosing_bot_to_open":
                    _weTypeFocusSettleTimer.Stop();
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_choosing_bot_to_open");
                    _prevForeground = IntPtr.Zero;
                    _focusWasActivated = false;
                    _choosingPanel.Visibility = Visibility.Visible;
                    _choosingPendingCard.Visibility = Visibility.Collapsed;
                    _choosingRetryBanner.Visibility = Visibility.Collapsed;
                    _chooseRetryBtn.Visibility = Visibility.Collapsed;
                    _choosingHeaderBlock.Text = "选择要切换查看的机器人（原地切换）";
                    BubbleUiHelpers.SetCaptionBarDefault(_chooseCaptionBar, "说「第一个~第六个 / 一号~六号 / 关闭」或点击");
                    RebuildBotRowsIfChanged(st.Bots, true);
                    break;

                case "toast":
                    _stabilizeTimer.Stop();
                    _waitingForStableText = false;
                    if (_weType != null) _weType.ReleaseHold("enter_toast");
                    _toastPanel.Visibility = Visibility.Visible;
                    _toastLabel.Text = string.IsNullOrWhiteSpace(st.ToastText) ? "已完成" : st.ToastText;
                    _toastLabel.Foreground = st.ToastOk ? GlassTheme.AccentGreen : GlassTheme.AccentAmber;
                    _toastLabel.HorizontalAlignment = st.ToastCanOpenBot ? HorizontalAlignment.Left : HorizontalAlignment.Center;
                    _toastOpenBtn.Visibility = st.ToastCanOpenBot ? Visibility.Visible : Visibility.Collapsed;
                    break;
            }

            UpdateLayout();
            PositionBubble();
        }

        private void RebuildPaletteBotsIfChanged(List<BotDto> bots) {
            var sb = new StringBuilder();
            if (bots != null) {
                foreach (var b in bots) {
                    sb.Append(b.Index).Append('|').Append(b.Name).Append('|').Append(b.LocationLabel).Append('|').Append(b.HighRisk).Append(';');
                }
            }
            string sig = sb.ToString();
            if (sig == _lastPaletteSignature && _paletteBotsStack.Children.Count > 0) return;
            _lastPaletteSignature = sig;
            _paletteBotsStack.Children.Clear();
            Button zeroKeep = _paletteButtons.ContainsKey(0) ? _paletteButtons[0] : null;
            _paletteButtons.Clear();
            if (zeroKeep != null) _paletteButtons[0] = zeroKeep;
            if (bots != null) {
                foreach (var b in bots) {
                    string loc = b.LocationLabel;
                    Button primaryBtn;
                    Button openBtn;
                    var rowGrid = BubbleUiHelpers.BuildPaletteBotRow(
                        b.Index,
                        b.Name,
                        loc,
                        b.HighRisk,
                        idx => {
                            UiLogger.Info("UI", "Palette bot row clicked index=" + idx);
                            if (TestBotSelectHook != null) TestBotSelectHook(idx);
                            if (_ipc != null) _ipc.SendSelectBot(idx);
                        },
                        idx => {
                            UiLogger.Info("UI", "Palette bot open clicked index=" + idx);
                            if (TestBotOpenHook != null) TestBotOpenHook(idx);
                            if (_ipc != null) _ipc.SendOpenBotWindow(idx);
                        },
                        out primaryBtn,
                        out openBtn);
                    _paletteButtons[b.Index] = primaryBtn;
                    _paletteBotsStack.Children.Add(rowGrid);
                }
            }
        }

        private void RebuildBotRowsIfChanged(List<BotDto> bots, bool openOnlyMode) {
            var sb = new StringBuilder();
            sb.Append(openOnlyMode ? "OPEN|" : "SEND|");
            if (bots != null) {
                foreach (var b in bots) {
                    sb.Append(b.Index).Append('|').Append(b.Name).Append('|').Append(b.LocationLabel).Append('|').Append(b.HighRisk).Append(';');
                }
            }
            string sig = sb.ToString();
            if (sig == _lastBotSignature && _botRowsStack.Children.Count > 0) return;
            _lastBotSignature = sig;
            _botRowsStack.Children.Clear();
            _chooseBotButtons.Clear();
            if (bots != null) {
                foreach (var b in bots) {
                    var rb = BubbleUiHelpers.BuildChoiceRow(b.Index, b.Name, b.LocationLabel, b.HighRisk, idx => {
                        if (openOnlyMode) {
                            UiLogger.Info("UI", "Switch-bot-to-open row clicked index=" + idx);
                            if (TestBotOpenHook != null) TestBotOpenHook(idx);
                            if (_ipc != null) _ipc.SendOpenBotWindow(idx);
                        } else {
                            UiLogger.Info("UI", "Bot row clicked index=" + idx);
                            if (TestBotSelectHook != null) TestBotSelectHook(idx);
                            if (_ipc != null) _ipc.SendSelectBot(idx);
                        }
                    });
                    _chooseBotButtons[b.Index] = rb;
                    _botRowsStack.Children.Add(rb);
                }
            }
            if (!openOnlyMode) {
                var otherBtn = BubbleUiHelpers.BuildChoiceRow(0, "其他", "编辑自定义内容", false, idx => {
                    if (_ipc != null) _ipc.SendSelectBot(idx);
                });
                _chooseBotButtons[0] = otherBtn;
                _botRowsStack.Children.Add(otherBtn);
            }
        }

        internal void OnScrollNeedsYou(string direction) {
            if (_needsYouPanel.Visibility != Visibility.Visible || _nyScrollViewer == null) return;
            string dir = (direction ?? "down").Trim().ToLowerInvariant();
            double before = _nyScrollViewer.VerticalOffset;
            double maxOff = _nyScrollViewer.ScrollableHeight;
            double pageStep = Math.Max(180.0, _nyScrollViewer.ViewportHeight * 0.80);
            string receipt;
            bool isWarn = false;

            if (dir == "top") {
                _nyScrollViewer.ScrollToTop();
                receipt = before <= 1.0 ? "已到顶部" : "已回顶部";
                isWarn = before <= 1.0;
            } else if (dir == "bottom") {
                _nyScrollViewer.ScrollToBottom();
                receipt = (maxOff - before) <= 1.0 ? "已到底部" : "已滚到底部";
                isWarn = (maxOff - before) <= 1.0;
            } else if (dir == "up") {
                double next = Math.Max(0.0, before - pageStep);
                _nyScrollViewer.ScrollToVerticalOffset(next);
                receipt = before <= 1.0 ? "已到顶部" : "已向上翻页";
                isWarn = before <= 1.0;
            } else {
                double next = Math.Min(maxOff, before + pageStep);
                _nyScrollViewer.ScrollToVerticalOffset(next);
                receipt = (maxOff - before) <= 1.0 ? "已到底部" : "已向下翻页";
                isWarn = (maxOff - before) <= 1.0;
            }
            ApplyLiveCaption(new LiveCaptionDto {
                Text = "",
                IsFinal = true,
                MatchedAction = receipt,
                HighlightIndex = isWarn ? -2 : -1,
                SpeechActive = false,
                RmsLevel = 0.0
            });
            UiLogger.Info("UI", "Voice scroll Needs-You dir=" + dir + " offset=" + (int)before + "->" + (int)_nyScrollViewer.VerticalOffset);
        }

        private void ResetAllCaptionBarsToDefault() {
            var all = new[] { _palCaptionBar, _nyCaptionBar, _nyConfCaptionBar, _previewCaptionBar, _chooseCaptionBar, _readingCaptionBar, _draftCaptionBar };
            for (int i = 0; i < all.Length; i++) {
                var bar = all[i];
                if (bar == null) continue;
                bar.HasLiveContent = false;
                bar.CaptionText.Text = bar.DefaultHint;
                bar.CaptionText.Foreground = GlassTheme.TextTertiary;
                bar.CaptionText.FontWeight = FontWeights.Normal;
                bar.ReceiptBadge.Visibility = Visibility.Collapsed;
            }
        }

        private VoiceCaptionBar ActiveCaptionBar() {
            if (_commandPalettePanel.Visibility == Visibility.Visible) return _palCaptionBar;
            if (_needsYouPanel.Visibility == Visibility.Visible) return _nyCaptionBar;
            if (_nyConfirmPanel.Visibility == Visibility.Visible) return _nyConfCaptionBar;
            if (_previewCardBorder.Visibility == Visibility.Visible) return _previewCaptionBar;
            if (_choosingPanel.Visibility == Visibility.Visible) return _chooseCaptionBar;
            if (_readingPanel.Visibility == Visibility.Visible) return _readingCaptionBar;
            if (_draftPanel.Visibility == Visibility.Visible) return _draftCaptionBar;
            return null;
        }

        internal bool ClickVisualBotRowForTest(bool isPalette, int visualOneBasedRow) {
            var stack = isPalette ? _paletteBotsStack : _botRowsStack;
            if (stack == null || visualOneBasedRow < 1 || visualOneBasedRow > stack.Children.Count) return false;
            var child = stack.Children[visualOneBasedRow - 1];
            Button btn = child as Button;
            if (btn == null) {
                var g = child as Grid;
                if (g != null && g.Children.Count > 0) btn = g.Children[0] as Button;
            }
            if (btn == null) return false;
            btn.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
            return true;
        }

        internal bool ClickVisualPaletteOpenForTest(int visualOneBasedRow) {
            if (_paletteBotsStack == null || visualOneBasedRow < 1 || visualOneBasedRow > _paletteBotsStack.Children.Count) return false;
            var g = _paletteBotsStack.Children[visualOneBasedRow - 1] as Grid;
            if (g == null || g.Children.Count < 2) return false;
            var openBtn = g.Children[1] as Button;
            if (openBtn == null) return false;
            openBtn.RaiseEvent(new RoutedEventArgs(System.Windows.Controls.Primitives.ButtonBase.ClickEvent));
            return true;
        }

        internal bool IsPreviewWarnBannerVisible {
            get { return _previewWarnBanner != null && _previewWarnBanner.Visibility == Visibility.Visible; }
        }

        internal string ActivePreviewReceiptText {
            get { return (_previewCaptionBar != null && _previewCaptionBar.ReceiptBadge.Visibility == Visibility.Visible) ? (_previewCaptionBar.ReceiptText.Text ?? "") : ""; }
        }

        private void ClearOptionPulse() {
            if (_pulsedButton != null) {
                _pulsedButton.Background = _pulsedOrigBg;
                _pulsedButton.BorderBrush = _pulsedOrigBorder;
                _pulsedButton = null;
                _pulsedOrigBg = null;
                _pulsedOrigBorder = null;
            }
            if (_pulsedWarnBanner != null) {
                _pulsedWarnBanner.Background = _pulsedWarnOrigBg;
                _pulsedWarnBanner.BorderBrush = _pulsedWarnOrigBorder;
                _pulsedWarnBanner = null;
                _pulsedWarnOrigBg = null;
                _pulsedWarnOrigBorder = null;
            }
        }

        private void PulseHighRiskWarnBanner() {
            ClearOptionPulse();
            Border target = null;
            if (_previewCardBorder.Visibility == Visibility.Visible && _previewWarnBanner.Visibility == Visibility.Visible) {
                target = _previewWarnBanner;
            } else if (_nyConfirmPanel.Visibility == Visibility.Visible && _nyConfWarnBanner.Visibility == Visibility.Visible) {
                target = _nyConfWarnBanner;
            }
            if (target == null) return;
            _pulsedWarnBanner = target;
            _pulsedWarnOrigBg = target.Background;
            _pulsedWarnOrigBorder = target.BorderBrush;
            target.Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x52, 0xD9, 0x77, 0x06));
            target.BorderBrush = GlassTheme.AccentAmber;
            _pulseTimer.Stop();
            _pulseTimer.Start();
        }

        private void PulseMatchedOption(int idx) {
            if (idx < 0) return;
            ClearOptionPulse();
            Button target = null;
            if (_commandPalettePanel.Visibility == Visibility.Visible && _paletteButtons.ContainsKey(idx)) {
                target = _paletteButtons[idx];
            } else if (_needsYouPanel.Visibility == Visibility.Visible && _nyOptionButtons.ContainsKey(idx)) {
                target = _nyOptionButtons[idx];
            } else if (_choosingPanel.Visibility == Visibility.Visible && _chooseBotButtons.ContainsKey(idx)) {
                target = _chooseBotButtons[idx];
            }
            if (target == null) return;
            _pulsedButton = target;
            _pulsedOrigBg = target.Background;
            _pulsedOrigBorder = target.BorderBrush;
            target.Background = new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x36, 0x00, 0x71, 0xE3));
            target.BorderBrush = GlassTheme.Blue;
            _pulseTimer.Stop();
            _pulseTimer.Start();
        }

        internal void ApplyLiveCaption(LiveCaptionDto dto) {
            if (dto == null) return;
            var bar = ActiveCaptionBar();
            if (bar == null) return;

            bool hasText = !string.IsNullOrWhiteSpace(dto.Text);
            bool hasAction = !string.IsNullOrWhiteSpace(dto.MatchedAction);
            if (hasText || hasAction) {
                bar.HasLiveContent = true;
                if (hasText) {
                    bar.CaptionText.Text = dto.IsFinal
                        ? ("听到：「" + dto.Text.Trim() + "」")
                        : ("听到：「" + dto.Text.Trim() + "…」");
                    bar.CaptionText.Foreground = GlassTheme.TextPrimary;
                    bar.CaptionText.FontWeight = FontWeights.Medium;
                }
                if (hasAction) {
                    bool isWarnReceipt = (dto.HighlightIndex == -2);
                    bar.ReceiptBadge.Background = isWarnReceipt
                        ? GlassTheme.BgWarn
                        : new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x22, 0x1A, 0x7A, 0x39));
                    bar.ReceiptBadge.BorderBrush = isWarnReceipt
                        ? GlassTheme.BorderWarn
                        : new SolidColorBrush(System.Windows.Media.Color.FromArgb(0x50, 0x1A, 0x7A, 0x39));
                    bar.ReceiptText.Foreground = isWarnReceipt ? GlassTheme.AccentAmber : GlassTheme.AccentGreen;
                    bar.ReceiptText.Text = dto.MatchedAction.Trim();
                    bar.ReceiptBadge.Visibility = Visibility.Visible;
                } else {
                    bar.ReceiptBadge.Visibility = Visibility.Collapsed;
                }
                if (dto.HighlightIndex == -2) {
                    PulseHighRiskWarnBanner();
                } else if (dto.HighlightIndex >= 0) {
                    PulseMatchedOption(dto.HighlightIndex);
                }
                _captionFadeTimer.Stop();
                _captionFadeTimer.Start();
            }
        }

        private void OnAnimTick(object sender, EventArgs e) {
            _animPhase += 0.22;
            bool listenVis = (_listeningPanel.Visibility == Visibility.Visible);
            bool prevVis = (_previewCardBorder.Visibility == Visibility.Visible);
            bool chooseVis = (_choosingPanel.Visibility == Visibility.Visible);
            bool nyVis = (_needsYouPanel.Visibility == Visibility.Visible);
            bool nyConfVis = (_nyConfirmPanel.Visibility == Visibility.Visible);
            bool palVis = (_commandPalettePanel.Visibility == Visibility.Visible);
            bool readVis = (_readingPanel.Visibility == Visibility.Visible);
            bool draftVis = (_draftPanel.Visibility == Visibility.Visible);

            if (listenVis || prevVis || chooseVis || nyVis || nyConfVis || palVis || readVis || draftVis) {
                for (int i = 0; i < 7; i++) {
                    double gentle = 0.06 * Math.Sin(_animPhase + i * 0.7);
                    double target = Math.Max(0.14, Math.Min(1.0, _barTargets[i] + gentle));
                    _barCurrent[i] = _barCurrent[i] * 0.65 + target * 0.35;
                    if (listenVis) _waveBars[i].Height = 5.0 + _barCurrent[i] * 21.0;
                }
                if (prevVis) for (int i = 0; i < 7; i++) _previewCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
                if (chooseVis) for (int i = 0; i < 7; i++) _chooseCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
                if (nyVis) for (int i = 0; i < 7; i++) _nyCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
                if (nyConfVis) for (int i = 0; i < 7; i++) _nyConfCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
                if (palVis) for (int i = 0; i < 7; i++) _palCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
                if (draftVis) for (int i = 0; i < 7; i++) _draftCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
                if (readVis) for (int i = 0; i < 5; i++) _readingCaptionBar.Bars[i].Height = 3.5 + _barCurrent[i] * 11.5;
            }
            if (_processingPanel.Visibility == Visibility.Visible) {
                for (int i = 0; i < 3; i++) {
                    double y = -4.5 * Math.Max(0.0, Math.Sin(_animPhase * 1.1 - i * 0.85));
                    var tt = _dots[i].RenderTransform as TranslateTransform;
                    if (tt != null) tt.Y = y;
                    _dots[i].Opacity = 0.45 + 0.55 * (Math.Max(0.0, -y) / 4.5);
                }
            }
        }

        internal void PositionBubble() {
            var wa = GlassTheme.GetMonitorWorkAreaDip(this, _prevForeground != IntPtr.Zero ? _prevForeground : GetForegroundWindow());
            double w = ActualWidth > 10 ? ActualWidth : Width;
            double h = ActualHeight > 10 ? ActualHeight : 68;
            string s = (_current != null && _current.State != null) ? _current.State : "standby";
            if (s == "reviewing_needs_you" || s == "listening_needs_you_custom") {
                Left = Math.Round(wa.Left + (wa.Width - w) * 0.5);
                Top = Math.Round(wa.Top + Math.Max(22, wa.Height * 0.07));
            } else if (s == "command_palette" || s == "choosing_bot_to_open" || s == "preview_wechat_draft" || _composing) {
                Left = Math.Round(wa.Left + (wa.Width - w) * 0.5);
                Top = Math.Round(wa.Top + wa.Height * 0.14);
            } else if (s == "confirming_needs_you_reply") {
                Left = Math.Round(wa.Left + (wa.Width - w) * 0.5);
                Top = Math.Round(wa.Top + wa.Height * 0.16);
            } else {
                Left = Math.Round(wa.Right - w - 18);
                Top = Math.Round(wa.Bottom - h - 54);
            }
        }

        internal void CaptureScreenshot(string pngPath) {
            UpdateLayout();
            PositionBubble();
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
                Directory.CreateDirectory(System.IO.Path.GetDirectoryName(pngPath));
                bmp.Save(pngPath, ImageFormat.Png);
            }
        }

        protected override void OnClosed(EventArgs e) {
            if (_weType != null) _weType.ReleaseHold("window_closed");
            if (_hwnd != IntPtr.Zero) {
                UnregisterHotKey(_hwnd, HOTKEY_WAKE);
            }
            base.OnClosed(e);
        }
    }
}
