using System;
using System.Diagnostics;
using System.Runtime.InteropServices;
using System.Text;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Interop;
using System.Windows.Media;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.1 Extracted focus, WeType probe/stabilization, hotkey, and Orca window foreground helpers
    /// for BubbleWindow (keeps every C# source file strictly under 1200 lines!).
    /// </summary>
    internal sealed partial class BubbleWindow {
        private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool IsIconic(IntPtr hWnd);

        private void AcquireForegroundForWeType(TextBox targetBox, ulong epoch, bool startWeType, bool waitHot, int settleMs) {
            _weTypeFocusSettleTimer.Stop();
            _fallbackAsrActive = false;
            if (_hwnd == IntPtr.Zero) {
                _hwnd = new WindowInteropHelper(this).Handle;
            }
            // P2-2: Re-capture foreground window when entering Listening from a visible no-activate card
            // (e.g. ReadingOrcaChat or continuous CommandPalette round 2) so focus restores cleanly afterward!
            if (_prevForeground == IntPtr.Zero) {
                IntPtr fg = GetForegroundWindow();
                if (fg != IntPtr.Zero && fg != _hwnd) {
                    _prevForeground = fg;
                    UiLogger.Info("Focus", "Captured prevForeground before Listening=0x" + fg.ToString("X"));
                }
            }
            SetNoActivateMode(false);
            _focusWasActivated = true;
            ShowActivated = true;
            if (Visibility != Visibility.Visible) {
                Visibility = Visibility.Visible;
            }
            WeTypeController.ActivateChineseKeyboardLayout();
            FocusTargetWindowAndBox(targetBox);

            if (startWeType && _weType != null) {
                SetDictationChannelPill("pending", "正在探测微信语音...");
                _pendingWeTypeEpoch = epoch;
                _pendingWeTypeWaitHot = waitHot;
                _pendingWeTypeTargetBox = targetBox;
                _weTypeFocusSettleTimer.Interval = TimeSpan.FromMilliseconds(Math.Max(110, settleMs));
                _weTypeFocusSettleTimer.Start();
            } else {
                ApplyDictationChannel(_current != null ? _current.DictationChannel : "pending",
                    _current != null ? _current.DictationChannelNote : "");
            }
        }

        private void FocusTargetWindowAndBox(TextBox targetBox) {
            if (_hwnd != IntPtr.Zero) {
                GlassTheme.SetNoActivateStyle(_hwnd, false);
                ShowWindow(_hwnd, 5); // SW_SHOW
                IntPtr curFg = GetForegroundWindow();
                uint curThread = GetCurrentThreadId();
                uint dummyPid;
                uint fgThread = (curFg != IntPtr.Zero) ? GetWindowThreadProcessId(curFg, out dummyPid) : 0;
                bool attached = false;
                if (fgThread != 0 && fgThread != curThread) {
                    attached = AttachThreadInput(fgThread, curThread, true);
                }
                BringWindowToTop(_hwnd);
                SetForegroundWindow(_hwnd);
                Activate();
                if (attached) {
                    AttachThreadInput(fgThread, curThread, false);
                }
                if (GetForegroundWindow() != _hwnd) {
                    Topmost = false;
                    Topmost = true;
                    BringWindowToTop(_hwnd);
                    SetForegroundWindow(_hwnd);
                    Activate();
                }
            }
            if (targetBox != null) {
                InputMethod.SetIsInputMethodEnabled(targetBox, true);
                InputMethod.SetPreferredImeState(targetBox, InputMethodState.On);
                targetBox.Focus();
                Keyboard.Focus(targetBox);
                targetBox.CaretIndex = targetBox.Text.Length;
            }
        }

        private void OnWeTypeFocusSettleTick(object sender, EventArgs e) {
            _weTypeFocusSettleTimer.Stop();
            ulong epCopy = _pendingWeTypeEpoch;
            if ((_current.State != "listening" && _current.State != "listening_needs_you_custom")
                || _current.Epoch != epCopy || _waitingForStableText) {
                return;
            }
            WeTypeController.ActivateChineseKeyboardLayout();
            if (_pendingWeTypeTargetBox != null && !_pendingWeTypeTargetBox.IsKeyboardFocused) {
                FocusTargetWindowAndBox(_pendingWeTypeTargetBox);
            }
            bool fgOk = (_hwnd != IntPtr.Zero && GetForegroundWindow() == _hwnd);
            bool tbFocused = (_pendingWeTypeTargetBox != null && _pendingWeTypeTargetBox.IsKeyboardFocused);
            bool noActCleared = !GlassTheme.IsNoActivateStyleSet(_hwnd);
            UiLogger.Info("WeType", string.Format("FocusCheck fgOk={0} tbFocused={1} noActivateCleared={2} epoch={3}", fgOk, tbFocused, noActCleared, epCopy));

            if (!fgOk || !tbFocused || !noActCleared) {
                UiLogger.Warn("WeType", "Focus preconditions unmet; skipping blind key hold -> FallbackLocalAsr");
                OnWeTypeProbeCompleted(epCopy, "fallback_local_asr", "focus_precondition_unmet");
                return;
            }

            if (_weType != null) {
                TextBox boxCap = _pendingWeTypeTargetBox;
                _weType.StartHoldAndProbe(epCopy, _pendingWeTypeWaitHot, () => FocusTargetWindowAndBox(boxCap));
            }
        }

        private void OnWeTypeProbeCompleted(ulong epoch, string status, string reason) {
            if ((_current.State != "listening" && _current.State != "listening_needs_you_custom")
                || _current.Epoch != epoch) {
                return;
            }
            _fallbackAsrActive = string.Equals(status, "fallback_local_asr", StringComparison.OrdinalIgnoreCase);
            if (string.Equals(status, "active", StringComparison.OrdinalIgnoreCase)) {
                SetDictationChannelPill("wetype_active", "微信语音收音中");
                _listenHintBlock.Text = "微信语音已激活，请直接说话（说完停顿 1.8 秒自动整理）";
            } else if (_fallbackAsrActive) {
                SetDictationChannelPill("fallback_local_asr", "本机语音识别中");
                _listenHintBlock.Text = "微信语音未弹起，已自动切换本机识别 · 请直接说话（说完停顿 1.8 秒上屏）";
            } else {
                SetDictationChannelPill("failed", "收音启动失败");
                _listenHintBlock.Text = "收音启动失败（" + reason + "），请点「重说」或「关闭」";
            }
            if (_ipc != null) {
                _ipc.SendWetypeProbeResult(epoch, status, reason);
            }
        }

        internal void ApplyDictationChannel(string channel, string message) {
            string ch = string.IsNullOrWhiteSpace(channel) ? "pending" : channel;
            _fallbackAsrActive = string.Equals(ch, "fallback_local_asr", StringComparison.OrdinalIgnoreCase);
            string label = !string.IsNullOrWhiteSpace(message)
                ? message
                : (ch == "wetype_active" ? "微信语音收音中"
                    : (ch == "fallback_local_asr" ? "本机语音识别中"
                        : (ch == "failed" ? "收音异常" : "正在探测微信语音...")));
            SetDictationChannelPill(ch, label);
        }

        private void SetDictationChannelPill(string channel, string text) {
            if (_listenWetypePill == null || _listenWetypePillText == null) return;
            _listenWetypePillText.Text = text;
            if (channel == "wetype_active") {
                _listenWetypePill.Background = new SolidColorBrush(Color.FromArgb(0x22, 0x1A, 0x7A, 0x39));
                _listenWetypePill.BorderBrush = new SolidColorBrush(Color.FromArgb(0x55, 0x1A, 0x7A, 0x39));
                _listenWetypePillText.Foreground = GlassTheme.AccentGreen;
            } else if (channel == "fallback_local_asr") {
                _listenWetypePill.Background = GlassTheme.BgWarn;
                _listenWetypePill.BorderBrush = GlassTheme.BorderWarn;
                _listenWetypePillText.Foreground = GlassTheme.AccentAmber;
            } else if (channel == "failed") {
                _listenWetypePill.Background = GlassTheme.BgRed;
                _listenWetypePill.BorderBrush = GlassTheme.BorderRed;
                _listenWetypePillText.Foreground = GlassTheme.AccentRed;
            } else {
                _listenWetypePill.Background = GlassTheme.BgBadgeBlue;
                _listenWetypePill.BorderBrush = new SolidColorBrush(Color.FromArgb(0x44, 0x00, 0x71, 0xE3));
                _listenWetypePillText.Foreground = GlassTheme.Blue;
            }
        }

        internal HotkeyApplyResult ApplyWakeHotkey(string mode) {
            string norm = string.IsNullOrWhiteSpace(mode) ? "ctrl_alt_space" : mode.Trim().ToLowerInvariant();
            _wakeHotkeyMode = norm;
            if (_hwnd == IntPtr.Zero) {
                return new HotkeyApplyResult { Ok = true, ErrorCode = 0, Mode = norm, Message = "待窗口初始化后注册" };
            }

            if (_wakeHotkeyRegistered) {
                UnregisterHotKey(_hwnd, HOTKEY_WAKE);
                _wakeHotkeyRegistered = false;
            }
            if (norm == "disabled") {
                UiLogger.Info("Hotkey", "Global wake hotkey disabled (voice-only mode)");
                if (_ipc != null) _ipc.SendHotkeyStatus(norm, true, "");
                return new HotkeyApplyResult { Ok = true, ErrorCode = 0, Mode = norm, Message = "已关闭全局快捷键（仅语音唤醒）" };
            }

            uint mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            uint vk = VK_SPACE;
            string label = "Ctrl+Alt+Space";
            if (norm == "alt_shift_space") {
                mods = MOD_ALT | MOD_SHIFT | MOD_NOREPEAT;
                vk = VK_SPACE;
                label = "Alt+Shift+Space";
            } else if (norm == "f9") {
                mods = MOD_NOREPEAT;
                vk = VK_F9;
                label = "F9";
            }
            _wakeHotkeyRegistered = RegisterHotKey(_hwnd, HOTKEY_WAKE, mods, vk);
            int err = _wakeHotkeyRegistered ? 0 : Marshal.GetLastWin32Error();
            UiLogger.Info("Hotkey", "RegisterHotKey(" + label + ") ok=" + _wakeHotkeyRegistered + " err=" + err);
            string msg = _wakeHotkeyRegistered
                ? ("已生效：" + label)
                : (err == 1409
                    ? ("快捷键 " + label + " 已被其他程序占用（err=1409），请切换其他快捷键或关闭")
                    : ("快捷键 " + label + " 注册失败（err=" + err + "）"));
            if (_ipc != null) _ipc.SendHotkeyStatus(norm, _wakeHotkeyRegistered, _wakeHotkeyRegistered ? "" : msg);
            return new HotkeyApplyResult { Ok = _wakeHotkeyRegistered, ErrorCode = err, Mode = norm, Message = msg };
        }

        private void CapturePreviousForegroundIfHidden() {
            if (Visibility == Visibility.Visible) return;
            IntPtr fg = GetForegroundWindow();
            if (fg != IntPtr.Zero && fg != _hwnd) {
                _prevForeground = fg;
                UiLogger.Info("Focus", "Captured prevForeground=0x" + fg.ToString("X"));
            }
        }

        private void RestorePreviousForeground() {
            IntPtr target = _prevForeground;
            _prevForeground = IntPtr.Zero;
            if (target != IntPtr.Zero && target != _hwnd && IsWindow(target)) {
                bool ok = SetForegroundWindow(target);
                UiLogger.Info("Focus", "Restored prevForeground=0x" + target.ToString("X") + " ok=" + ok);
            }
        }

        /// <summary>
        /// P1-4: Strict Orca bot window title prefix boundary check so "助理" NEVER matches "主助理 — Orca"!
        /// Strips optional leading Orca status/spinner glyph (e.g. "◌ ") before exact boundary matching.
        /// </summary>
        internal static bool MatchesOrcaBotWindowTitle(string title, string botName) {
            if (string.IsNullOrWhiteSpace(title) || string.IsNullOrWhiteSpace(botName)) return false;
            string needle = botName.Trim();
            string clean = title.TrimStart();
            while (clean.Length > 0 && !char.IsLetterOrDigit(clean[0]) && clean[0] != '_') {
                clean = clean.Substring(1).TrimStart();
            }
            return clean.Equals(needle, StringComparison.OrdinalIgnoreCase)
                || clean.StartsWith(needle + " ", StringComparison.OrdinalIgnoreCase)
                || clean.StartsWith(needle + "—", StringComparison.OrdinalIgnoreCase)
                || clean.StartsWith(needle + " (", StringComparison.OrdinalIgnoreCase);
        }

        /// <summary>
        /// v6.1 Safe foreground helper after official `orca open` / `orca window focus` succeeds:
        /// 1) Clears `_prevForeground` so Toast auto-dismiss NEVER yanks focus back to an older app!
        /// 2) Gently raises the opened Orca bot window if Windows foreground lock kept it behind.
        /// </summary>
        internal void FocusOrcaBotWindow(string botName) {
            _prevForeground = IntPtr.Zero;
            _focusWasActivated = false;

            IntPtr exactMatch = IntPtr.Zero;
            IntPtr fallbackOrca = IntPtr.Zero;
            string needle = (botName ?? "").Trim();

            EnumWindows((h, lParam) => {
                if (!IsWindowVisible(h) || h == _hwnd) return true;
                uint pid;
                GetWindowThreadProcessId(h, out pid);
                try {
                    using (var p = Process.GetProcessById((int)pid)) {
                        if (!string.Equals(p.ProcessName, "Orca", StringComparison.OrdinalIgnoreCase)) {
                            return true;
                        }
                    }
                } catch {
                    return true;
                }
                var sb = new StringBuilder(256);
                GetWindowText(h, sb, sb.Capacity);
                string title = sb.ToString();
                if (!string.IsNullOrEmpty(needle) && MatchesOrcaBotWindowTitle(title, needle)) {
                    exactMatch = h;
                    return false;
                }
                if (fallbackOrca == IntPtr.Zero && !string.IsNullOrWhiteSpace(title)) {
                    fallbackOrca = h;
                }
                return true;
            }, IntPtr.Zero);

            IntPtr target = (exactMatch != IntPtr.Zero) ? exactMatch : fallbackOrca;
            if (target == IntPtr.Zero) {
                UiLogger.Warn("Focus", "FocusOrcaBotWindow: no visible Orca window found for bot=" + needle);
                return;
            }
            IntPtr curFg = GetForegroundWindow();
            if (curFg == target) {
                UiLogger.Info("Focus", "FocusOrcaBotWindow already foreground hwnd=0x" + target.ToString("X") + " bot=" + needle);
                return;
            }
            if (IsIconic(target)) {
                ShowWindow(target, 9); // SW_RESTORE
            }
            uint curThread = GetCurrentThreadId();
            uint fgPid;
            uint fgThread = (curFg != IntPtr.Zero) ? GetWindowThreadProcessId(curFg, out fgPid) : 0;
            bool attached = false;
            if (fgThread != 0 && fgThread != curThread) {
                attached = AttachThreadInput(fgThread, curThread, true);
            }
            BringWindowToTop(target);
            bool ok = SetForegroundWindow(target);
            if (attached) {
                AttachThreadInput(fgThread, curThread, false);
            }
            UiLogger.Info("Focus", "FocusOrcaBotWindow hwnd=0x" + target.ToString("X") + " bot=" + needle + " ok=" + ok);
        }
    }
}
