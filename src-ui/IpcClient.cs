using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net.Sockets;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

namespace OrcaVoiceV5 {
    internal sealed class BotDto {
        public int Index;
        public string Name;
        public string LocationLabel;
        public string Specialty;
        public bool HighRisk;
    }

    internal sealed class NeedsYouOptionDto {
        public int Index;
        public string Label = "";
        public string Detail = "";
        public bool Recommended = false;
    }

    internal sealed class NeedsYouDecisionDto {
        public string Question = "";
        public bool Multi = false;
        public List<NeedsYouOptionDto> Options = new List<NeedsYouOptionDto>();
    }

    internal sealed class NeedsYouItemDto {
        public string Environment = "local";
        public string HostLabel = "本机";
        public string BotName = "";
        public bool HighRisk = false;
        public ulong Number = 0;
        public string EventId = "";
        public string Title = "";
        public string Context = "";
        public string Prompt = "";
        public bool Multi = false;
        public List<NeedsYouOptionDto> Options = new List<NeedsYouOptionDto>();
        public List<NeedsYouDecisionDto> Decisions = new List<NeedsYouDecisionDto>();
    }

    internal sealed class StateDto {
        public string State = "standby";
        public ulong Epoch = 0;
        public string LiveText = "";
        public string PendingPrompt = "";
        public string StatusHint = "";
        public BotDto SelectedBot = null;
        public BotDto ReadingBot = null;
        public List<BotDto> Bots = new List<BotDto>();
        public string ToastText = "";
        public bool ToastOk = true;
        public bool ToastCanOpenBot = false;
        public bool WetypeActive = false;
        public bool WakeViaHotkey = false;
        public List<NeedsYouItemDto> NeedsYouItems = new List<NeedsYouItemDto>();
        public int NeedsYouIndex = 0;
        public string NeedsYouReplyText = "";
        public int NeedsYouReplyOptionIndex = 0;
        public List<string> FailedHosts = new List<string>();
        public string DictationChannel = "pending";
        public string DictationChannelNote = "";
        public bool RetryPromptOnly = false;
        public bool ContinuousMode = false;
        public int ContinuousTimeoutSec = 0;
        /// <summary>v7.0: the open WeChat chat, what a dictation is for (`wechat`, `search` or empty), and a numbered list.</summary>
        public string WechatRecipient = "";
        public string DictationFor = "";
        /// <summary>The text that 「继续说」 adds to.</summary>
        public string TextBefore = "";
        public List<string> Choices = new List<string>();
    }

    internal sealed class ReleaseWetypeDto {
        public ulong Epoch = 0;
        public string Reason = "";
    }

    internal sealed class DictationChannelDto {
        public ulong Epoch = 0;
        public string Channel = "pending";
        public string Message = "";
    }

    internal sealed class LiveCaptionDto {
        public string Text = "";
        public bool IsFinal = false;
        public string MatchedAction = "";
        public int HighlightIndex = -1;
        public bool SpeechActive = false;
        public double RmsLevel = 0;
    }

    internal sealed class FocusOrcaWindowDto {
        public string BotName = "";
        public string WindowKey = "";
    }

    internal sealed class SwitchOrcaBotInplaceDto {
        public ulong Epoch = 0;
        public string BotName = "";
        public string HostName = "local";
    }

    /// <summary>v6.3.0 `switch_app` / `open_wechat_contact`; WechatName is only set for the latter.</summary>
    internal sealed class SwitchAppDto {
        public ulong Epoch = 0;
        public string TargetId = "";
        public string Label = "";
        public string[] Processes = new string[0];
        public string[] WindowClasses = new string[0];
        public string[] WindowTitles = new string[0];
        public string WechatName = "";
        /// <summary>v7.0.0 `app_control` only: what to do, and whether the window may be raised for it.</summary>
        public string Action = "";
        public bool Raise = false;
    }

    internal sealed class ScrollOrcaChatDto {
        public ulong Epoch = 0;
        public string Direction = "down";
    }

    internal sealed class SettingsSnapshotDto {
        public int ProtocolVersion = 6;
        public string CoreVersion = "7.1.0";
        public string WakeWord = "小冰小冰";
        public string RouterBackend = "local_qwen3_0.6b";
        public string CloudWireApi = "responses";
        public string CloudBaseUrl = "";
        public string CloudModel = "";
        public string CloudReasoningEffort = "none";
        public bool HasApiKey = false;
        public bool Enrolled = false;
        public int EnrolledCount = 0;
        public double DtwThreshold = 0;
        public int KwsSelfCheckHits = 0;
        public bool LlmLoaded = false;
        public string WakeHotkey = "ctrl_alt_space";
        public int ContinuousListenSec = 30;
        public string AsrMode = "auto";
        public string AsrCloudBaseUrl = "";
        public string AsrCloudModel = "";
        public bool HasAsrApiKey = false;
        public string AsrLanguageMode = "zh_yue";
        public bool EvalRecording = false;
        public int EvalRecordingCount = 0;
        public VoiceStateDto Voice = new VoiceStateDto();
    }

    internal sealed class CloudModelsDto {
        public bool Ok = false;
        public List<string> Models = new List<string>();
        public string Error = "";
    }

    internal sealed class CloudTestDto {
        public bool Ok = false;
        public ulong LatencyMs = 0;
        public string Model = "";
        public string Message = "";
    }

    internal sealed class EnrollStatusDto {
        public bool Active = false;
        public int Step = 0;
        public int Total = 3;
        public string Hint = "";
        public bool Completed = false;
        public bool Ok = true;
        public int KwsHits = 0;
        public double Threshold = 0;
        public double MedianRms = 0;
    }

    internal sealed class CmdEnrollItemDto {
        public string Slug = "";
        public string Label = "";
        public string CanonicalCmd = "";
        public int Takes = 0;
        public bool Enrolled = false;
    }

    internal sealed class CmdEnrollStatusDto {
        public bool Active = false;
        public string CurrentSlug = "";
        public string CurrentLabel = "";
        public int Step = 0;
        public int Total = 10;
        public string Hint = "";
        public bool Ok = true;
        public int EnrolledCount = 0;
        public List<CmdEnrollItemDto> Items = new List<CmdEnrollItemDto>();
    }

    /// <summary>
    /// v6.0 Resilient IPC client (P1):
    /// - Protocol version 6 handshake (`hello` / `hello_ack`)
    /// - Exponential backoff reconnect (200ms -> 500ms -> 1s -> 2s -> cap 5s; silent during 3s cold boot)
    /// - Core crash self-healing: after >= 3 disconnects, checks process liveness & restarts Core (max 3/min)
    /// </summary>
    internal sealed partial class CoreIpcClient : IDisposable {
        internal const int ExpectedProtocolVersion = 6;

        private readonly string _coreExePath;
        private readonly int _port;
        private readonly bool _dryRun;
        private readonly JavaScriptSerializer _json = new JavaScriptSerializer();
        private Process _coreProc;
        private TcpClient _tcp;
        private StreamWriter _writer;
        private readonly object _writeLock = new object();
        private volatile bool _disposed;
        private volatile bool _connected;
        private volatile bool _allowAutoRespawn = true;
        private Thread _readThread;
        private DateTime _startedUtc;
        private readonly Queue<DateTime> _restartTimestamps = new Queue<DateTime>();

        public bool IsConnected { get { return _connected; } }
        public int CoreProtocolVersion { get; private set; }
        public string CoreVersion { get; private set; }

        public event Action<StateDto> StateReceived;
        public event Action<double[]> LevelsReceived;
        public event Action<ReleaseWetypeDto> ReleaseWetypeReceived;
        public event Action<DictationChannelDto> DictationChannelReceived;
        public event Action<string> OpenSettingsReceived;
        public event Action<string> HideSettingsReceived;
        public event Action<string> ScrollNeedsYouReceived;
        public event Action<FocusOrcaWindowDto> FocusOrcaWindowReceived;
        public event Action<SwitchOrcaBotInplaceDto> SwitchOrcaBotInplaceReceived;
        public event Action<ScrollOrcaChatDto> ScrollOrcaChatReceived;
        public event Action<SwitchAppDto> SwitchAppReceived;
        public event Action<SwitchAppDto> OpenWechatContactReceived;
        public event Action<SwitchAppDto> AppControlReceived;
        public event Action<LiveCaptionDto> LiveCaptionReceived;
        public event Action<SettingsSnapshotDto> SettingsSnapshotReceived;
        public event Action<CloudModelsDto> CloudModelsReceived;
        public event Action<CloudTestDto> CloudTestReceived;
        /// <summary>v7.0.1: whether the speech service answered the test sound.</summary>
        public event Action<CloudTestDto> AsrTestReceived;
        public event Action<EnrollStatusDto> EnrollStatusReceived;
        public event Action<CmdEnrollStatusDto> CmdEnrollStatusReceived;
        public event Action<bool> ConnectionStateChanged;

        public CoreIpcClient(string coreExePath, int port = 18742, bool dryRun = false) {
            _coreExePath = coreExePath;
            _port = port;
            _dryRun = dryRun;
            CoreVersion = "";
        }

        public void Start(bool spawnCore = true) {
            _allowAutoRespawn = spawnCore;
            _startedUtc = DateTime.UtcNow;
            if (spawnCore && File.Exists(_coreExePath)) {
                EnsureCoreRunning("initial_boot");
            }
            _readThread = new Thread(ReadLoop) { IsBackground = true, Name = "CoreIpcRead" };
            _readThread.Start();
        }

        private bool IsCoreProcessAlive() {
            try {
                if (_coreProc != null && !_coreProc.HasExited) return true;
                var procs = Process.GetProcessesByName("orcavoice-core");
                bool alive = procs != null && procs.Length > 0;
                if (procs != null) {
                    foreach (var p in procs) {
                        try { p.Dispose(); } catch { }
                    }
                }
                return alive;
            } catch {
                return false;
            }
        }

        private bool CanRestartCoreRateLimited() {
            var now = DateTime.UtcNow;
            while (_restartTimestamps.Count > 0 && (now - _restartTimestamps.Peek()).TotalSeconds > 60.0) {
                _restartTimestamps.Dequeue();
            }
            if (_restartTimestamps.Count >= 3) {
                UiLogger.Warn("IPC", "Core auto-restart rate limit reached (3/min); backing off");
                return false;
            }
            _restartTimestamps.Enqueue(now);
            return true;
        }

        private void EnsureCoreRunning(string reason) {
            try {
                using (var probe = new TcpClient()) {
                    var ar = probe.BeginConnect("127.0.0.1", _port, null, null);
                    if (ar.AsyncWaitHandle.WaitOne(180) && probe.Connected) {
                        probe.EndConnect(ar);
                        UiLogger.Info("IPC", "Existing orcavoice-core detected on port " + _port);
                        return;
                    }
                }
            } catch {
                // Expected while core is not listening yet
            }

            if (IsCoreProcessAlive()) {
                return;
            }
            if (!File.Exists(_coreExePath)) {
                UiLogger.Warn("IPC", "orcavoice-core.exe not found at " + _coreExePath);
                return;
            }
            if (!CanRestartCoreRateLimited()) {
                return;
            }

            try {
                var psi = new ProcessStartInfo {
                    FileName = _coreExePath,
                    Arguments = _dryRun ? "--dry-run" : "",
                    UseShellExecute = false,
                    CreateNoWindow = true,
                    WindowStyle = ProcessWindowStyle.Hidden,
                    WorkingDirectory = Path.GetDirectoryName(_coreExePath)
                };
                _coreProc = Process.Start(psi);
                UiLogger.Info("IPC", "Spawned orcavoice-core.exe (" + reason + ") pid=" + (_coreProc != null ? _coreProc.Id.ToString() : "null"));
            } catch (Exception ex) {
                UiLogger.Error("IPC", "Failed to spawn orcavoice-core.exe", ex);
            }
        }

        private void ReadLoop() {
            int[] backoffMs = new int[] { 200, 500, 1000, 2000, 5000 };
            int failCount = 0;

            while (!_disposed) {
                try {
                    var client = new TcpClient();
                    client.NoDelay = true;
                    client.Connect("127.0.0.1", _port);
                    _tcp = client;
                    var stream = client.GetStream();
                    lock (_writeLock) {
                        _writer = new StreamWriter(stream, new UTF8Encoding(false)) { AutoFlush = true };
                    }
                    failCount = 0;
                    _connected = true;
                    NotifyConnection(true);
                    UiLogger.Info("IPC", "Connected to core 127.0.0.1:" + _port);
                    SendHello();

                    using (var reader = new StreamReader(stream, Encoding.UTF8)) {
                        string line;
                        while (!_disposed && (line = reader.ReadLine()) != null) {
                            if (string.IsNullOrWhiteSpace(line)) continue;
                            DispatchLine(line);
                        }
                    }
                } catch (Exception ex) {
                    failCount++;
                    bool inColdBootGrace = (DateTime.UtcNow - _startedUtc).TotalSeconds < 3.5;
                    if (!_disposed && !inColdBootGrace) {
                        UiLogger.Warn("IPC", "Disconnected / retry #" + failCount + ": " + ex.Message);
                    }
                } finally {
                    if (_connected) {
                        _connected = false;
                        NotifyConnection(false);
                    }
                    lock (_writeLock) { _writer = null; }
                    try { if (_tcp != null) _tcp.Close(); } catch { }
                    _tcp = null;
                }

                if (_disposed) break;

                // Core crash self-healing: after >= 3 failures (or sudden disconnect when Core died), relaunch Core!
                if (_allowAutoRespawn && failCount >= 3 && !IsCoreProcessAlive()) {
                    UiLogger.Warn("IPC", "Detected orcavoice-core.exe exited; auto-restarting Core");
                    EnsureCoreRunning("crash_recovery");
                }

                int delay = backoffMs[Math.Min(failCount > 0 ? failCount - 1 : 0, backoffMs.Length - 1)];
                Thread.Sleep(delay);
            }
        }

        private void NotifyConnection(bool ok) {
            var h = ConnectionStateChanged;
            if (h != null) h(ok);
        }

        private void DispatchLine(string line) {
            try {
                var dict = _json.Deserialize<Dictionary<string, object>>(line);
                if (dict == null || !dict.ContainsKey("event")) return;
                string ev = Convert.ToString(dict["event"]);

                if (ev == "hello_ack") {
                    CoreProtocolVersion = (int)GetDouble(dict, "protocol_version");
                    CoreVersion = GetStr(dict, "core_version", "");
                    bool compat = GetBool(dict, "compatible") && (CoreProtocolVersion == ExpectedProtocolVersion);
                    if (!compat) {
                        UiLogger.Warn("IPC", "Protocol version mismatch! core=" + CoreVersion + " proto=" + CoreProtocolVersion + " expected=" + ExpectedProtocolVersion);
                    } else {
                        UiLogger.Info("IPC", "Handshake hello_ack core=" + CoreVersion + " proto=" + CoreProtocolVersion + " compat=True");
                    }
                } else if (ev == "levels") {
                    var arr = dict.ContainsKey("bars") ? dict["bars"] as System.Collections.ArrayList : null;
                    if (arr != null && arr.Count == 7) {
                        var bars = new double[7];
                        for (int i = 0; i < 7; i++) bars[i] = Convert.ToDouble(arr[i]);
                        var h = LevelsReceived;
                        if (h != null) h(bars);
                    }
                } else if (ev == "release_wetype") {
                    var dto = new ReleaseWetypeDto {
                        Epoch = GetUlong(dict, "epoch"),
                        Reason = GetStr(dict, "reason", "")
                    };
                    var h = ReleaseWetypeReceived;
                    if (h != null) h(dto);
                } else if (ev == "dictation_channel") {
                    var dto = new DictationChannelDto {
                        Epoch = GetUlong(dict, "epoch"),
                        Channel = GetStr(dict, "channel", "pending"),
                        Message = GetStr(dict, "message", "")
                    };
                    var h = DictationChannelReceived;
                    if (h != null) h(dto);
                } else if (ev == "open_settings") {
                    string tab = GetStr(dict, "tab", "enroll");
                    UiLogger.Info("IPC", "Received open_settings tab=" + tab);
                    var h = OpenSettingsReceived;
                    if (h != null) h(tab);
                } else if (ev == "hide_settings") {
                    string reason = GetStr(dict, "reason", "voice");
                    UiLogger.Info("IPC", "Received hide_settings reason=" + reason);
                    var h = HideSettingsReceived;
                    if (h != null) h(reason);
                } else if (ev == "scroll_needs_you") {
                    string dir = GetStr(dict, "direction", "down");
                    var h = ScrollNeedsYouReceived;
                    if (h != null) h(dir);
                } else if (ev == "focus_orca_window") {
                    var dto = new FocusOrcaWindowDto {
                        BotName = GetStr(dict, "bot_name", ""),
                        WindowKey = GetStr(dict, "window_key", "")
                    };
                    var h = FocusOrcaWindowReceived;
                    if (h != null) h(dto);
                } else if (ev == "switch_orca_bot_inplace") {
                    var dto = new SwitchOrcaBotInplaceDto {
                        Epoch = GetUlong(dict, "epoch"),
                        BotName = GetStr(dict, "bot_name", ""),
                        HostName = GetStr(dict, "host_name", "local")
                    };
                    var h = SwitchOrcaBotInplaceReceived;
                    if (h != null) h(dto);
                } else if (ev == "switch_app" || ev == "open_wechat_contact" || ev == "app_control") {
                    var dto = new SwitchAppDto {
                        Epoch = GetUlong(dict, "epoch"),
                        TargetId = GetStr(dict, "target_id", ""),
                        Label = GetStr(dict, "label", ""),
                        Processes = GetStrings(dict, "processes"),
                        WindowClasses = GetStrings(dict, "window_classes"),
                        WindowTitles = GetStrings(dict, "window_titles"),
                        WechatName = GetStr(dict, "wechat_name", ""),
                        Action = GetStr(dict, "action", ""),
                        Raise = GetBool(dict, "raise")
                    };
                    var h = ev == "switch_app" ? SwitchAppReceived : ev == "app_control" ? AppControlReceived : OpenWechatContactReceived;
                    if (h != null) h(dto);
                } else if (ev == "scroll_orca_chat") {
                    var dto = new ScrollOrcaChatDto {
                        Epoch = GetUlong(dict, "epoch"),
                        Direction = GetStr(dict, "direction", "down")
                    };
                    var h = ScrollOrcaChatReceived;
                    if (h != null) h(dto);
                } else if (ev == "live_caption") {
                    var dto = new LiveCaptionDto {
                        Text = GetStr(dict, "text", ""),
                        IsFinal = GetBool(dict, "is_final"),
                        MatchedAction = GetStr(dict, "matched_action", ""),
                        HighlightIndex = (int)GetDouble(dict, "highlight_index"),
                        SpeechActive = GetBool(dict, "speech_active"),
                        RmsLevel = GetDouble(dict, "rms_level")
                    };
                    var h = LiveCaptionReceived;
                    if (h != null) h(dto);
                } else if (ev == "settings_snapshot") {
                    var dto = new SettingsSnapshotDto {
                        ProtocolVersion = (int)GetDouble(dict, "protocol_version"),
                        CoreVersion = GetStr(dict, "core_version", "7.1.0"),
                        WakeWord = GetStr(dict, "wake_word", "小冰小冰"),
                        RouterBackend = GetStr(dict, "router_backend", "local_qwen3_0.6b"),
                        CloudWireApi = GetStr(dict, "cloud_wire_api", "responses"),
                        CloudBaseUrl = GetStr(dict, "cloud_base_url", ""),
                        CloudModel = GetStr(dict, "cloud_model", ""),
                        CloudReasoningEffort = GetStr(dict, "cloud_reasoning_effort", "none"),
                        HasApiKey = GetBool(dict, "has_api_key"),
                        Enrolled = GetBool(dict, "enrolled"),
                        EnrolledCount = (int)GetDouble(dict, "enrolled_count"),
                        DtwThreshold = GetDouble(dict, "dtw_threshold"),
                        KwsSelfCheckHits = (int)GetDouble(dict, "kws_self_check_hits"),
                        LlmLoaded = GetBool(dict, "llm_loaded"),
                        WakeHotkey = GetStr(dict, "wake_hotkey", "ctrl_alt_space"),
                        ContinuousListenSec = dict.ContainsKey("continuous_listen_sec") ? (int)GetDouble(dict, "continuous_listen_sec") : 30
                    };
                    ParseAsrSettings(dict, dto);
                    var h = SettingsSnapshotReceived;
                    if (h != null) h(dto);
                } else if (ev == "cloud_models") {
                    var dto = new CloudModelsDto {
                        Ok = GetBool(dict, "ok"),
                        Error = GetStr(dict, "error", "")
                    };
                    if (dict.ContainsKey("models") && dict["models"] is System.Collections.ArrayList) {
                        foreach (var m in (System.Collections.ArrayList)dict["models"]) {
                            if (m != null) dto.Models.Add(m.ToString());
                        }
                    }
                    var h = CloudModelsReceived;
                    if (h != null) h(dto);
                } else if (ev == "cloud_test" || ev == "asr_test") {
                    var dto = new CloudTestDto {
                        Ok = GetBool(dict, "ok"),
                        LatencyMs = GetUlong(dict, "latency_ms"),
                        Model = GetStr(dict, "model", ""),
                        Message = GetStr(dict, "message", "")
                    };
                    var h = ev == "asr_test" ? AsrTestReceived : CloudTestReceived;
                    if (h != null) h(dto);
                } else if (ev == "enroll_status") {
                    var dto = new EnrollStatusDto {
                        Active = GetBool(dict, "active"),
                        Step = (int)GetDouble(dict, "step"),
                        Total = (int)GetDouble(dict, "total"),
                        Hint = GetStr(dict, "hint", ""),
                        Completed = GetBool(dict, "completed"),
                        Ok = GetBool(dict, "ok"),
                        KwsHits = (int)GetDouble(dict, "kws_hits"),
                        Threshold = GetDouble(dict, "threshold"),
                        MedianRms = GetDouble(dict, "median_rms")
                    };
                    var h = EnrollStatusReceived;
                    if (h != null) h(dto);
                } else if (ev == "cmd_enroll_status") {
                    var dto = new CmdEnrollStatusDto {
                        Active = GetBool(dict, "active"),
                        CurrentSlug = GetStr(dict, "current_slug", ""),
                        CurrentLabel = GetStr(dict, "current_label", ""),
                        Step = (int)GetDouble(dict, "step"),
                        Total = (int)GetDouble(dict, "total"),
                        Hint = GetStr(dict, "hint", ""),
                        Ok = GetBool(dict, "ok"),
                        EnrolledCount = (int)GetDouble(dict, "enrolled_count")
                    };
                    if (dict.ContainsKey("items") && dict["items"] is System.Collections.ArrayList) {
                        foreach (var raw in (System.Collections.ArrayList)dict["items"]) {
                            var id = raw as Dictionary<string, object>;
                            if (id != null) {
                                dto.Items.Add(new CmdEnrollItemDto {
                                    Slug = GetStr(id, "slug", ""),
                                    Label = GetStr(id, "label", ""),
                                    CanonicalCmd = GetStr(id, "canonical_cmd", ""),
                                    Takes = (int)GetDouble(id, "takes"),
                                    Enrolled = GetBool(id, "enrolled")
                                });
                            }
                        }
                    }
                    var h = CmdEnrollStatusReceived;
                    if (h != null) h(dto);
                } else if (ev == "state") {
                    var st = new StateDto {
                        State = GetStr(dict, "state", "standby"),
                        Epoch = GetUlong(dict, "epoch"),
                        LiveText = GetStr(dict, "live_text", ""),
                        PendingPrompt = GetStr(dict, "pending_prompt", ""),
                        StatusHint = GetStr(dict, "status_hint", ""),
                        ToastText = GetStr(dict, "toast_text", ""),
                        ToastOk = GetBool(dict, "toast_ok"),
                        ToastCanOpenBot = GetBool(dict, "toast_can_open_bot"),
                        WetypeActive = GetBool(dict, "wetype_active"),
                        WakeViaHotkey = GetBool(dict, "wake_via_hotkey"),
                        NeedsYouIndex = (int)GetDouble(dict, "needs_you_index"),
                        NeedsYouReplyText = GetStr(dict, "needs_you_reply_text", ""),
                        NeedsYouReplyOptionIndex = (int)GetDouble(dict, "needs_you_reply_option_index"),
                        DictationChannel = GetStr(dict, "dictation_channel", "pending"),
                        DictationChannelNote = GetStr(dict, "dictation_channel_note", ""),
                        RetryPromptOnly = GetBool(dict, "retry_prompt_only"),
                        ContinuousMode = GetBool(dict, "continuous_mode"),
                        ContinuousTimeoutSec = (int)GetDouble(dict, "continuous_timeout_sec")
                    };
                    if (dict.ContainsKey("selected_bot") && dict["selected_bot"] is Dictionary<string, object>) {
                        st.SelectedBot = ParseBot((Dictionary<string, object>)dict["selected_bot"]);
                    }
                    if (dict.ContainsKey("reading_bot") && dict["reading_bot"] is Dictionary<string, object>) {
                        st.ReadingBot = ParseBot((Dictionary<string, object>)dict["reading_bot"]);
                    }
                    if (dict.ContainsKey("bots") && dict["bots"] is System.Collections.ArrayList) {
                        foreach (var item in (System.Collections.ArrayList)dict["bots"]) {
                            var bd = item as Dictionary<string, object>;
                            if (bd != null) st.Bots.Add(ParseBot(bd));
                        }
                    }
                    if (dict.ContainsKey("needs_you_items") && dict["needs_you_items"] is System.Collections.ArrayList) {
                        foreach (var it in (System.Collections.ArrayList)dict["needs_you_items"]) {
                            var idict = it as Dictionary<string, object>;
                            if (idict != null) st.NeedsYouItems.Add(ParseNeedsYouItem(idict));
                        }
                    }
                    if (dict.ContainsKey("failed_hosts") && dict["failed_hosts"] is System.Collections.ArrayList) {
                        foreach (var fh in (System.Collections.ArrayList)dict["failed_hosts"]) {
                            if (fh != null) st.FailedHosts.Add(fh.ToString());
                        }
                    }
                    ParseDesktopState(dict, st);
                    var h = StateReceived;
                    if (h != null) h(st);
                } else {
                    DispatchDesktop(ev, dict);
                }
            } catch (Exception ex) {
                // The message of a JSON error quotes the line itself.
                UiLogger.Warn("IPC", "DispatchLine failed: " + ex.GetType().Name);
            }
        }

        private static List<NeedsYouOptionDto> ParseOptions(object raw) {
            var res = new List<NeedsYouOptionDto>();
            var arr = raw as System.Collections.ArrayList;
            if (arr == null) return res;
            foreach (var o in arr) {
                var od = o as Dictionary<string, object>;
                if (od != null) {
                    res.Add(new NeedsYouOptionDto {
                        Index = (int)GetDouble(od, "index"),
                        Label = GetStr(od, "label", ""),
                        Detail = GetStr(od, "detail", ""),
                        Recommended = GetBool(od, "recommended")
                    });
                }
            }
            return res;
        }

        private static NeedsYouItemDto ParseNeedsYouItem(Dictionary<string, object> d) {
            var item = new NeedsYouItemDto {
                Environment = GetStr(d, "environment", "local"),
                HostLabel = GetStr(d, "host_label", "本机"),
                BotName = GetStr(d, "bot_name", ""),
                HighRisk = GetBool(d, "high_risk"),
                Number = GetUlong(d, "number"),
                EventId = GetStr(d, "event_id", ""),
                Title = GetStr(d, "title", ""),
                Context = GetStr(d, "context", ""),
                Prompt = GetStr(d, "prompt", ""),
                Multi = GetBool(d, "multi")
            };
            if (d.ContainsKey("options")) {
                item.Options = ParseOptions(d["options"]);
            }
            if (d.ContainsKey("decisions") && d["decisions"] is System.Collections.ArrayList) {
                foreach (var dec in (System.Collections.ArrayList)d["decisions"]) {
                    var dd = dec as Dictionary<string, object>;
                    if (dd != null) {
                        item.Decisions.Add(new NeedsYouDecisionDto {
                            Question = GetStr(dd, "question", ""),
                            Multi = GetBool(dd, "multi"),
                            Options = dd.ContainsKey("options") ? ParseOptions(dd["options"]) : new List<NeedsYouOptionDto>()
                        });
                    }
                }
            }
            return item;
        }

        private static BotDto ParseBot(Dictionary<string, object> d) {
            return new BotDto {
                Index = (int)GetDouble(d, "index"),
                Name = GetStr(d, "name", ""),
                LocationLabel = GetStr(d, "location_label", ""),
                Specialty = GetStr(d, "specialty", ""),
                HighRisk = GetBool(d, "high_risk")
            };
        }

        private static string[] GetStrings(Dictionary<string, object> d, string key) {
            object v;
            var list = d.TryGetValue(key, out v) ? v as System.Collections.ArrayList : null;
            return list == null ? new string[0] : Array.ConvertAll(list.ToArray(), x => Convert.ToString(x));
        }

        private static string GetStr(Dictionary<string, object> d, string k, string def) {
            object v;
            return (d.TryGetValue(k, out v) && v != null) ? v.ToString() : def;
        }

        private static double GetDouble(Dictionary<string, object> d, string k) {
            object v;
            if (d.TryGetValue(k, out v) && v != null) {
                try { return Convert.ToDouble(v); } catch (Exception ex) { UiLogger.Warn("IPC", "GetDouble(" + k + "): " + ex.Message); }
            }
            return 0.0;
        }

        private static ulong GetUlong(Dictionary<string, object> d, string k) {
            object v;
            if (d.TryGetValue(k, out v) && v != null) {
                try { return Convert.ToUInt64(v); } catch (Exception ex) { UiLogger.Warn("IPC", "GetUlong(" + k + "): " + ex.Message); }
            }
            return 0;
        }

        private static bool GetBool(Dictionary<string, object> d, string k) {
            object v;
            if (d.TryGetValue(k, out v) && v != null) {
                try { return Convert.ToBoolean(v); } catch (Exception ex) { UiLogger.Warn("IPC", "GetBool(" + k + "): " + ex.Message); }
            }
            return false;
        }

        public void SendHello() {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "hello" },
                { "protocol_version", ExpectedProtocolVersion },
                { "client", "OrcaVoice-UI-7.1.0" }
            });
        }

        public void SendGetCmdEnrollStatus() { SendCommand("get_cmd_enroll_status"); }
        public void SendStartCmdEnrollAll() { SendCommand("start_cmd_enroll_all"); }
        public void SendClearAllCmdEnroll() { SendCommand("clear_all_cmd_enroll"); }
        public void SendCancelCmdEnroll() { SendCommand("cancel_cmd_enroll"); }

        public void SendStartCmdEnroll(string slug) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "start_cmd_enroll" },
                { "slug", slug ?? "" }
            });
        }

        public void SendClearCmdEnroll(string slug) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "clear_cmd_enroll" },
                { "slug", slug ?? "" }
            });
        }

        public void SendCommand(string cmdName) {
            SendRaw(new Dictionary<string, object> { { "cmd", cmdName } });
        }

        public void SendWetypeProbeResult(ulong epoch, string status, string reason) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "wetype_probe_result" },
                { "epoch", epoch },
                { "status", status ?? "failed" },
                { "reason", reason ?? "" }
            });
        }

        public void SendUpdateDraftText(string text, ulong epoch) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "update_draft_text" },
                { "text", text ?? "" },
                { "epoch", epoch }
            });
        }

        public void SendHotkeyStatus(string mode, bool registered, string error) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "hotkey_status" },
                { "mode", mode ?? "" },
                { "registered", registered },
                { "error", error ?? "" }
            });
        }

        public void SendWetypePartial(string text, ulong epoch) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "wetype_partial" },
                { "text", text ?? "" },
                { "epoch", epoch }
            });
        }

        public void SendWetypeProgress(int len, ulong epoch) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "wetype_progress" },
                { "len", len },
                { "epoch", epoch }
            });
        }

        public void SendWetypeFinal(string text, ulong epoch) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "wetype_final" },
                { "text", text ?? "" },
                { "epoch", epoch }
            });
        }

        public void SendManualFinishListening(ulong epoch) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "manual_finish_listening" },
                { "epoch", epoch }
            });
        }

        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendConfirmSend(string text, ulong epoch) {
            return SendRaw(new Dictionary<string, object> {
                { "cmd", "confirm_send" },
                { "text", text ?? "" },
                { "epoch", epoch }
            });
        }

        public void SendSelectBot(int index) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "select_bot" },
                { "index", index }
            });
        }

        public void SendOpenBotWindow(int index) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "open_bot_window" },
                { "index", index }
            });
        }

        public void SendOpenActiveBotWindow() {
            SendCommand("open_active_bot_window");
        }

        public void SendScrollOrcaPage(string direction) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "scroll_orca_page" },
                { "direction", direction ?? "down" }
            });
        }

        public void SendAppBarAction(string action) {
            SendRaw(new Dictionary<string, object> { { "cmd", "app_bar_action" }, { "action", action } });
        }

        public void SendOrcaActionResult(ulong epoch, string action, bool ok, string status, string botName, string detail) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "orca_action_result" },
                { "epoch", epoch },
                { "action", action ?? "" },
                { "ok", ok },
                { "status", status ?? "failed" },
                { "bot_name", botName ?? "" },
                { "detail", detail ?? "" }
            });
        }

        public void SendSelectNeedsYouOption(int index) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "select_needs_you_option" },
                { "index", index }
            });
        }

        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendConfirmNeedsYouReply(string text, ulong epoch) {
            return SendRaw(new Dictionary<string, object> {
                { "cmd", "confirm_needs_you_reply" },
                { "text", text ?? "" },
                { "epoch", epoch }
            });
        }

        public void SendSettingsVisibility(bool visible) {
            SendRaw(new Dictionary<string, object> {
                { "cmd", "settings_visibility" },
                { "visible", visible }
            });
        }

        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendUpdateSettings(
            string routerBackend,
            string wireApi,
            string baseUrl,
            string model,
            string reasoningEffort,
            string apiKeyOrNull,
            string wakeHotkeyOrNull = null,
            int? continuousListenSec = null,
            AsrSettings asr = null) {
            var d = new Dictionary<string, object> {
                { "cmd", "update_settings" },
                { "router_backend", routerBackend ?? "local_qwen3_0.6b" },
                { "cloud_wire_api", wireApi ?? "responses" },
                { "cloud_base_url", baseUrl ?? "" },
                { "cloud_model", model ?? "" },
                { "cloud_reasoning_effort", reasoningEffort ?? "none" }
            };
            if (!string.IsNullOrWhiteSpace(apiKeyOrNull)) {
                d["api_key"] = apiKeyOrNull;
            }
            if (!string.IsNullOrWhiteSpace(wakeHotkeyOrNull)) {
                d["wake_hotkey"] = wakeHotkeyOrNull;
            }
            if (continuousListenSec.HasValue) {
                d["continuous_listen_sec"] = continuousListenSec.Value;
            }
            if (asr != null) {
                AddAsrSettings(d, asr);
            }
            return SendRaw(d);
        }

        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendFetchCloudModels(string baseUrl, string apiKeyOrNull) {
            var d = new Dictionary<string, object> {
                { "cmd", "fetch_cloud_models" },
                { "base_url", baseUrl ?? "" }
            };
            if (!string.IsNullOrWhiteSpace(apiKeyOrNull)) {
                d["api_key"] = apiKeyOrNull;
            }
            return SendRaw(d);
        }

        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendTestCloudConnection(
            string baseUrl,
            string wireApi,
            string model,
            string reasoningEffort,
            string apiKeyOrNull) {
            var d = new Dictionary<string, object> {
                { "cmd", "test_cloud_connection" },
                { "base_url", baseUrl ?? "" },
                { "wire_api", wireApi ?? "responses" },
                { "model", model ?? "" },
                { "reasoning_effort", reasoningEffort ?? "none" }
            };
            if (!string.IsNullOrWhiteSpace(apiKeyOrNull)) {
                d["api_key"] = apiKeyOrNull;
            }
            return SendRaw(d);
        }

        /// <summary>False when the core is not connected and nothing was sent.</summary>
        public bool SendTestAsrConnection(AsrSettings asr) {
            var d = new Dictionary<string, object> {
                { "cmd", "test_asr_connection" },
                { "base_url", asr.BaseUrl ?? "" },
                { "model", asr.Model ?? "" }
            };
            if (!string.IsNullOrWhiteSpace(asr.ApiKey)) {
                d["api_key"] = asr.ApiKey;
            }
            return SendRaw(d);
        }

        /// <summary>
        /// The only way out. Messages hold API keys and the text of private messages, so a log line may name
        /// the command and nothing else.
        /// </summary>
        private bool SendRaw(Dictionary<string, object> message) {
            string cmd = Convert.ToString(message["cmd"]), problem = "not connected";
            lock (_writeLock) {
                try {
                    if (_writer != null) {
                        _writer.WriteLine(_json.Serialize(message));
                        return true;
                    }
                } catch (Exception ex) {
                    problem = ex.GetType().Name;
                }
            }
            UiLogger.Warn("IPC", "not sent: " + cmd + " (" + problem + ")");
            return false;
        }

        public void Dispose() {
            if (_disposed) return;
            if (_allowAutoRespawn) {
                try { SendCommand("shutdown_core"); } catch { }
            }
            _disposed = true;
            if (_allowAutoRespawn) {
                Thread.Sleep(150);
            }
            lock (_writeLock) {
                try { if (_writer != null) _writer.Dispose(); } catch { }
                _writer = null;
            }
            try { if (_tcp != null) _tcp.Close(); } catch { }
            try {
                if (_coreProc != null && !_coreProc.HasExited) {
                    _coreProc.Kill();
                }
            } catch { }
        }
    }
}
