using System;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Threading;

namespace OrcaVoiceV5 {
    /// <summary>
    /// v6.0 Deterministic WeType (LCtrl + LWin) driver (P0-3, P2):
    /// - Real hardware scan codes via MapVirtualKey(vk, MAPVK_VK_TO_VSC) + SendInput return check.
    /// - Switches thread keyboard layout to Chinese/WeType HKL (0x08040804) before holding.
    /// - Objective Win32 window probe (`wetype.flutter.setting` / "语音输入" + IsWindowVisible) within 500ms.
    /// - 1 retry on failure -> automatic release + FallbackLocalAsr signal (<1.5s total).
    /// - ZERO Thread.Sleep on WPF UI thread (all sequencing driven by DispatcherTimer).
    /// </summary>
    internal sealed class WeTypeController : IDisposable {
        private const ushort VK_LCONTROL = 0xA2;
        private const ushort VK_LWIN = 0x5B;
        private const ushort VK_CONTROL = 0x11;
        private const ushort VK_MENU = 0x12;
        private const ushort VK_SPACE = 0x20;
        private const ushort VK_MASK = 0xE8;

        private const uint INPUT_KEYBOARD = 1;
        private const uint KEYEVENTF_EXTENDEDKEY = 0x0001;
        private const uint KEYEVENTF_KEYUP = 0x0002;
        private const uint MAPVK_VK_TO_VSC = 0;
        private const uint KLF_ACTIVATE = 0x00000001;

        [StructLayout(LayoutKind.Sequential)]
        private struct INPUT {
            public uint type;
            public InputUnion U;
        }

        [StructLayout(LayoutKind.Explicit)]
        private struct InputUnion {
            [FieldOffset(0)] public KEYBDINPUT ki;
            [FieldOffset(0)] public MOUSEINPUT mi;
            [FieldOffset(0)] public HARDWAREINPUT hi;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct KEYBDINPUT {
            public ushort wVk;
            public ushort wScan;
            public uint dwFlags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct MOUSEINPUT {
            public int dx;
            public int dy;
            public uint mouseData;
            public uint dwFlags;
            public uint time;
            public IntPtr dwExtraInfo;
        }

        [StructLayout(LayoutKind.Sequential)]
        private struct HARDWAREINPUT {
            public uint uMsg;
            public ushort wParamL;
            public ushort wParamH;
        }

        private delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern uint SendInput(uint nInputs, INPUT[] pInputs, int cbSize);

        [DllImport("user32.dll")]
        private static extern uint MapVirtualKey(uint uCode, uint uMapType);

        [DllImport("user32.dll")]
        private static extern short GetAsyncKeyState(int vKey);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr LoadKeyboardLayout(string pwszKLID, uint Flags);

        [DllImport("user32.dll")]
        private static extern IntPtr ActivateKeyboardLayout(IntPtr hkl, uint Flags);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern IntPtr FindWindow(string lpClassName, string lpWindowName);

        [DllImport("user32.dll")]
        private static extern bool IsWindowVisible(IntPtr hWnd);

        [DllImport("user32.dll")]
        private static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetClassName(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        private static extern int GetWindowText(IntPtr hWnd, StringBuilder lpString, int nMaxCount);

        private readonly object _lock = new object();
        private bool _holding = false;
        private ulong _holdEpoch = 0;
        private readonly DispatcherTimer _watchdog;
        private readonly DispatcherTimer _seqTimer;
        private readonly DispatcherTimer _probeTimer;

        // Async start/probe state machine (zero UI-thread Thread.Sleep!)
        private int _startPhase = 0; // 0=idle, 1=wait_hotkey_release, 2=lctrl_sent, 3=retry_wait
        private int _waitHotElapsedMs = 0;
        private ulong _pendingEpoch = 0;
        private int _retryCount = 0;
        private DateTime _probeStartedUtc = DateTime.MinValue;
        private Action _refocusCallback = null;

        // Async release step (LWin Up -> 18ms -> LCtrl Up)
        private readonly DispatcherTimer _releaseStepTimer;
        private bool _pendingLctrlUp = false;

        public event Action<ulong> WatchdogExpired;
        /// <summary>
        /// Fires objectively after Win32 window probing:
        /// status = "active" | "fallback_local_asr" | "failed"
        /// </summary>
        public event Action<ulong, string, string> ProbeCompleted;

        public bool IsHolding {
            get { lock (_lock) return _holding; }
        }

        public WeTypeController() {
            _watchdog = new DispatcherTimer { Interval = TimeSpan.FromSeconds(45) };
            _watchdog.Tick += (s, e) => {
                ulong ep;
                lock (_lock) ep = _holdEpoch;
                UiLogger.Warn("WeType", "45s safety watchdog triggered; releasing epoch=" + ep);
                ReleaseHold("watchdog_45s");
                var h = WatchdogExpired;
                if (h != null) h(ep);
            };

            _seqTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(18) };
            _seqTimer.Tick += OnStartSequenceTick;

            _probeTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(40) };
            _probeTimer.Tick += OnProbeTick;

            _releaseStepTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(18) };
            _releaseStepTimer.Tick += (s, e) => {
                _releaseStepTimer.Stop();
                if (_pendingLctrlUp) {
                    _pendingLctrlUp = false;
                    SendKey(VK_LCONTROL, true, false);
                }
            };

            AppDomain.CurrentDomain.ProcessExit += (s, e) => ForceReleaseOnExit();
        }

        internal static bool ActivateChineseKeyboardLayout() {
            try {
                IntPtr hkl = LoadKeyboardLayout("00000804", KLF_ACTIVATE);
                if (hkl == IntPtr.Zero) {
                    hkl = new IntPtr(0x08040804);
                }
                IntPtr prev = ActivateKeyboardLayout(hkl, 0);
                UiLogger.Info("WeType", "ActivateChineseKeyboardLayout hkl=0x" + hkl.ToString("X") + " prev=0x" + prev.ToString("X"));
                return hkl != IntPtr.Zero;
            } catch (Exception ex) {
                UiLogger.Warn("WeType", "ActivateChineseKeyboardLayout failed: " + ex.Message);
                return false;
            }
        }

        /// <summary>
        /// Objective Win32 probe for real WeType voice overlay window (`wetype.flutter.setting` / "语音输入").
        /// NEVER uses an internal boolean stub!
        /// </summary>
        internal static bool IsWeTypeVoiceWindowVisible() {
            string sim = Environment.GetEnvironmentVariable("ORCAVOICE_SIMULATE_WETYPE_UNAVAILABLE");
            if (string.Equals(sim, "1", StringComparison.OrdinalIgnoreCase)
                || string.Equals(sim, "true", StringComparison.OrdinalIgnoreCase)) {
                return false;
            }

            IntPtr exact = FindWindow("wetype.flutter.setting", "语音输入");
            if (exact != IntPtr.Zero && IsWindowVisible(exact)) {
                return true;
            }

            bool found = false;
            var clsSb = new StringBuilder(128);
            var txtSb = new StringBuilder(128);
            EnumWindows((hWnd, lParam) => {
                if (!IsWindowVisible(hWnd)) return true;
                clsSb.Length = 0;
                GetClassName(hWnd, clsSb, clsSb.Capacity);
                string cls = clsSb.ToString();
                if (string.Equals(cls, "wetype.flutter.setting", StringComparison.OrdinalIgnoreCase)) {
                    txtSb.Length = 0;
                    GetWindowText(hWnd, txtSb, txtSb.Capacity);
                    string txt = txtSb.ToString();
                    if (string.IsNullOrEmpty(txt) || txt.IndexOf("语音", StringComparison.Ordinal) >= 0) {
                        found = true;
                        return false;
                    }
                }
                return true;
            }, IntPtr.Zero);
            return found;
        }

        private static bool SendKey(ushort vk, bool keyUp, bool extended) {
            ushort scan = (ushort)MapVirtualKey(vk, MAPVK_VK_TO_VSC);
            uint flags = (keyUp ? KEYEVENTF_KEYUP : 0u) | (extended ? KEYEVENTF_EXTENDEDKEY : 0u);
            var inp = new INPUT {
                type = INPUT_KEYBOARD,
                U = new InputUnion {
                    ki = new KEYBDINPUT {
                        wVk = vk,
                        wScan = scan,
                        dwFlags = flags,
                        time = 0,
                        dwExtraInfo = IntPtr.Zero
                    }
                }
            };
            uint sent = SendInput(1, new[] { inp }, Marshal.SizeOf(typeof(INPUT)));
            if (sent != 1) {
                UiLogger.Warn("WeType", "SendInput failed vk=0x" + vk.ToString("X") + " scan=0x" + scan.ToString("X") + " err=" + Marshal.GetLastWin32Error());
                return false;
            }
            return true;
        }

        private static bool IsKeyDown(int vk) {
            return (GetAsyncKeyState(vk) & 0x8000) != 0;
        }

        /// <summary>
        /// Non-blocking async StartHold + 500ms Win32 window probe (+ 1 automatic retry -> FallbackLocalAsr).
        /// </summary>
        public void StartHoldAndProbe(ulong epoch, bool waitHotkeyRelease, Action refocusCallback) {
            CancelPendingTimers();
            _pendingEpoch = epoch;
            _retryCount = 0;
            _waitHotElapsedMs = 0;
            _refocusCallback = refocusCallback;

            ActivateChineseKeyboardLayout();

            if (waitHotkeyRelease && (IsKeyDown(VK_CONTROL) || IsKeyDown(VK_MENU) || IsKeyDown(VK_SPACE))) {
                _startPhase = 1;
                _seqTimer.Interval = TimeSpan.FromMilliseconds(18);
                _seqTimer.Start();
            } else {
                BeginPressLCtrl();
            }
        }

        private void BeginPressLCtrl() {
            lock (_lock) {
                if (_holding) {
                    UiLogger.Info("WeType", "StartHold ignored: already holding epoch=" + _holdEpoch);
                    return;
                }
            }
            if (_pendingLctrlUp) {
                _releaseStepTimer.Stop();
                _pendingLctrlUp = false;
                SendKey(VK_LCONTROL, true, false);
            }
            bool ok = SendKey(VK_LCONTROL, false, false);
            if (!ok) {
                EmitProbeResult(_pendingEpoch, "fallback_local_asr", "sendinput_lctrl_blocked");
                return;
            }
            _startPhase = 2;
            _seqTimer.Interval = TimeSpan.FromMilliseconds(18);
            _seqTimer.Start();
        }

        private void OnStartSequenceTick(object sender, EventArgs e) {
            if (_startPhase == 1) {
                _waitHotElapsedMs += 18;
                if ((!IsKeyDown(VK_CONTROL) && !IsKeyDown(VK_MENU) && !IsKeyDown(VK_SPACE)) || _waitHotElapsedMs >= 400) {
                    _seqTimer.Stop();
                    UiLogger.Info("WeType", "Hotkey physical release settled in " + _waitHotElapsedMs + "ms");
                    BeginPressLCtrl();
                }
                return;
            }
            if (_startPhase == 2) {
                _seqTimer.Stop();
                _startPhase = 0;
                bool ok = SendKey(VK_LWIN, false, true);
                if (!ok) {
                    SendKey(VK_LCONTROL, true, false);
                    EmitProbeResult(_pendingEpoch, "fallback_local_asr", "sendinput_lwin_blocked");
                    return;
                }
                lock (_lock) {
                    _holding = true;
                    _holdEpoch = _pendingEpoch;
                }
                _watchdog.Stop();
                _watchdog.Start();
                _probeStartedUtc = DateTime.UtcNow;
                _probeTimer.Start();
                UiLogger.Info("WeType", "Hold STARTED (wScan+HKL), probing wetype.flutter.setting epoch=" + _pendingEpoch + " attempt=" + (_retryCount + 1));
                return;
            }
            if (_startPhase == 3) {
                _seqTimer.Stop();
                _startPhase = 0;
                ActivateChineseKeyboardLayout();
                if (_refocusCallback != null) {
                    _refocusCallback();
                }
                BeginPressLCtrl();
            }
        }

        private void OnProbeTick(object sender, EventArgs e) {
            ulong ep = _pendingEpoch;
            if (!IsHolding || _holdEpoch != ep) {
                _probeTimer.Stop();
                return;
            }
            if (IsWeTypeVoiceWindowVisible()) {
                _probeTimer.Stop();
                int elapsed = (int)(DateTime.UtcNow - _probeStartedUtc).TotalMilliseconds;
                UiLogger.Info("WeType", "Probe OK: wetype.flutter.setting visible in " + elapsed + "ms (epoch=" + ep + ", attempt=" + (_retryCount + 1) + ")");
                EmitProbeResult(ep, "active", "wetype_window_visible_" + elapsed + "ms");
                return;
            }
            double waited = (DateTime.UtcNow - _probeStartedUtc).TotalMilliseconds;
            if (waited < 420.0) {
                return;
            }
            _probeTimer.Stop();
            if (_retryCount < 1) {
                _retryCount++;
                UiLogger.Warn("WeType", "Probe MISS after 420ms (attempt 1); releasing and retrying once for epoch=" + ep);
                ReleaseHold("probe_miss_retry");
                _startPhase = 3;
                _seqTimer.Interval = TimeSpan.FromMilliseconds(80);
                _seqTimer.Start();
                return;
            }
            UiLogger.Warn("WeType", "Probe MISS after retry (epoch=" + ep + "); releasing keys & falling back to local SenseVoiceSmall ASR");
            ReleaseHold("probe_failed_fallback_local_asr");
            EmitProbeResult(ep, "fallback_local_asr", "wetype_window_not_visible_after_retry");
        }

        private void EmitProbeResult(ulong epoch, string status, string reason) {
            var h = ProbeCompleted;
            if (h != null) h(epoch, status, reason);
        }

        private void CancelPendingTimers() {
            _seqTimer.Stop();
            _probeTimer.Stop();
            _startPhase = 0;
        }

        /// <summary>
        /// Start-Menu-safe async release: Mask key + LWin Up FIRST -> 18ms DispatcherTimer -> LCtrl Up.
        /// Zero Thread.Sleep on UI thread!
        /// </summary>
        public void ReleaseHold(string reason) {
            CancelPendingTimers();
            bool released = false;
            ulong ep = 0;
            lock (_lock) {
                if (!_holding) return;
                ep = _holdEpoch;
                SendKey(VK_MASK, false, false);
                SendKey(VK_MASK, true, false);
                SendKey(VK_LWIN, true, true);
                _holding = false;
                released = true;
            }
            _watchdog.Stop();
            if (released) {
                _pendingLctrlUp = true;
                _releaseStepTimer.Stop();
                _releaseStepTimer.Start();
                UiLogger.Info("WeType", "Hold RELEASED (LWin Up -> async LCtrl Up), epoch=" + ep + " reason=" + reason);
            }
        }

        private void ForceReleaseOnExit() {
            try {
                bool wasHolding = false;
                lock (_lock) {
                    if (_holding) {
                        _holding = false;
                        wasHolding = true;
                    }
                }
                if (wasHolding || _pendingLctrlUp) {
                    _pendingLctrlUp = false;
                    SendKey(VK_MASK, false, false);
                    SendKey(VK_MASK, true, false);
                    SendKey(VK_LWIN, true, true);
                    Thread.Sleep(15);
                    SendKey(VK_LCONTROL, true, false);
                }
            } catch {
                // Best effort during process teardown
            }
        }

        public void Dispose() {
            ForceReleaseOnExit();
        }
    }
}
