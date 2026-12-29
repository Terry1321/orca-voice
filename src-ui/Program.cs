using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows;
using System.Windows.Threading;
using Forms = System.Windows.Forms;

namespace OrcaVoiceV5 {
    internal static class Program {
        private static Mutex _singleInstance;
        private static Forms.NotifyIcon _tray;

        [DllImport("user32.dll")]
        private static extern short GetAsyncKeyState(int vKey);

        [DllImport("user32.dll")]
        private static extern bool AllowSetForegroundWindow(int dwProcessId);

        [DllImport("user32.dll", SetLastError = true)]
        private static extern bool RegisterHotKey(IntPtr hWnd, int id, uint fsModifiers, uint vk);

        [DllImport("user32.dll")]
        private static extern bool UnregisterHotKey(IntPtr hWnd, int id);

        [STAThread]
        internal static int Main(string[] args) {
            GlassTheme.EnablePerMonitorV2Dpi();
            UiLogger.Info("App", "OrcaVoice v7.1.0 starting args=" + string.Join(" ", args));

            bool gate2Wetype = false;
            bool gate4UiMd = false;
            bool gate5Resilience = false;
            bool v611InplaceLive = false;
            bool captureV6Shots = false;
            string shotDir = "";
            string readingShotPath = "";
            string v612ShotDir = "";
            bool dryRun = false;
            bool openEnroll = false;

            for (int i = 0; i < args.Length; i++) {
                if (args[i] == "--selftest-wechat") {
                    return WeChatSelfTest.Run(i + 1 < args.Length ? args[i + 1] : "");
                } else if (args[i] == "--selftest-v70") {
                    return DesktopSelfTest.Run(i + 1 < args.Length ? args[i + 1] : "");
                } else if (args[i] == "--selftest-v710") {
                    return VoiceSelfTest.Run(i + 1 < args.Length ? args[i + 1] : "");
                } else if (args[i] == "--capture-v70-shots" && i + 1 < args.Length) {
                    return DesktopSelfTest.CaptureCards(args[i + 1]);
                } else if (args[i] == "--e2e-gate2-wetype-live") {
                    gate2Wetype = true;
                } else if (args[i] == "--e2e-gate4-ui-markdown") {
                    gate4UiMd = true;
                } else if (args[i] == "--e2e-gate5-resilience") {
                    gate5Resilience = true;
                } else if (args[i] == "--e2e-v611-inplace-live") {
                    v611InplaceLive = true;
                } else if (args[i] == "--capture-v6-shots" && i + 1 < args.Length) {
                    captureV6Shots = true;
                    shotDir = args[++i];
                } else if (args[i] == "--capture-v611-reading-shot" && i + 1 < args.Length) {
                    readingShotPath = args[++i];
                } else if (args[i] == "--capture-v612-shots" && i + 1 < args.Length) {
                    v612ShotDir = args[++i];
                } else if (args[i] == "--dry-run") {
                    dryRun = true;
                } else if (args[i] == "--enroll") {
                    openEnroll = true;
                }
            }

            if (gate2Wetype) return RunGate2WeTypeLive();
            if (gate4UiMd) return RunGate4UiMarkdown();
            if (gate5Resilience) return RunGate5Resilience();
            if (v611InplaceLive) return RunV611InplaceLive();
            if (!string.IsNullOrEmpty(readingShotPath)) return RunCaptureV611ReadingShot(readingShotPath);
            if (!string.IsNullOrEmpty(v612ShotDir)) return RunCaptureV612Shots(v612ShotDir);
            if (captureV6Shots) return RunCaptureV6Shots(shotDir);

            bool createdNew;
            _singleInstance = new Mutex(true, "Local\\OrcaVoice_v5_SingleInstance", out createdNew);
            if (!createdNew) {
                bool bg = Array.Exists(args, a => string.Equals(a, "--background", StringComparison.OrdinalIgnoreCase));
                if (bg) {
                    UiLogger.Info("App", "Secondary --background launch ignored (already running)");
                    return 0;
                }
                string tab = openEnroll ? "enroll" : "cloud";
                string payload = "{\"cmd\":\"open_settings\",\"tab\":\"" + tab + "\"}";
                // P1 Cold-start double-click resilience: retry up to 5s while Core loads ONNX models!
                AllowSetForegroundWindow(-1);
                bool delivered = false;
                var startUtc = DateTime.UtcNow;
                while ((DateTime.UtcNow - startUtc).TotalMilliseconds < 5200) {
                    try {
                        using (var client = new TcpClient()) {
                            client.Connect("127.0.0.1", 18742);
                            client.NoDelay = true;
                            client.ReceiveTimeout = 600;
                            var stream = client.GetStream();
                            var bytes = new UTF8Encoding(false).GetBytes(payload + "\n");
                            stream.Write(bytes, 0, bytes.Length);
                            stream.Flush();
                            try { client.Client.Shutdown(SocketShutdown.Send); } catch { }
                            using (var r = new StreamReader(stream, Encoding.UTF8, false, 1024, true)) {
                                r.ReadLine();
                            }
                            delivered = true;
                            break;
                        }
                    } catch {
                        Thread.Sleep(200);
                    }
                }
                UiLogger.Info("App", "Secondary open_settings IPC delivered=" + delivered + " elapsed=" + (int)(DateTime.UtcNow - startUtc).TotalMilliseconds + "ms");
                return 0;
            }

            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            string coreExe = Path.Combine(baseDir, "orcavoice-core.exe");

            using (var weType = new WeTypeController())
            using (var ipc = new CoreIpcClient(coreExe, 18742, dryRun)) {
                app.DispatcherUnhandledException += (s, e) => {
                    UiLogger.Error("App", "DispatcherUnhandledException", e.Exception);
                    weType.ReleaseHold("unhandled_exception");
                };

                var win = new BubbleWindow(ipc, weType);
                win.Visibility = Visibility.Collapsed;
                win.Show();
                win.Visibility = Visibility.Collapsed;

                var settingsWin = new SettingsWindow(ipc);

                ipc.StateReceived += st => win.Dispatcher.BeginInvoke(new Action(() => {
                    win.ApplyState(st);
                    settingsWin.SyncCoreStateForEnroll(st.State);
                }));
                ipc.LevelsReceived += lv => win.Dispatcher.BeginInvoke(new Action(() => {
                    win.ApplyLevels(lv);
                    if (settingsWin.IsVisible) settingsWin.ApplyLevels(lv);
                }));
                ipc.ReleaseWetypeReceived += rw => win.Dispatcher.BeginInvoke(new Action(() => win.OnReleaseWetypeRequested(rw)));
                ipc.DictationChannelReceived += dc => win.Dispatcher.BeginInvoke(new Action(() => win.ApplyDictationChannel(dc.Channel, dc.Message)));
                ipc.OpenSettingsReceived += tab => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ShowAndFocus(tab)));
                ipc.HideSettingsReceived += reason => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.HideFromVoice()));
                ipc.ScrollNeedsYouReceived += dir => win.Dispatcher.BeginInvoke(new Action(() => win.OnScrollNeedsYou(dir)));
                ipc.FocusOrcaWindowReceived += fw => win.Dispatcher.BeginInvoke(new Action(() => win.FocusOrcaBotWindow(fw.BotName)));
                ipc.SwitchOrcaBotInplaceReceived += sw => win.Dispatcher.BeginInvoke(new Action(() => win.HandleSwitchOrcaBotInplace(sw)));
                ipc.ScrollOrcaChatReceived += sc => win.Dispatcher.BeginInvoke(new Action(() => win.HandleScrollOrcaChat(sc)));
                ipc.SwitchAppReceived += sa => win.Dispatcher.BeginInvoke(new Action(() => win.HandleSwitchApp(sa)));
                ipc.OpenWechatContactReceived += wc => win.Dispatcher.BeginInvoke(new Action(() => win.HandleOpenWechatContact(wc)));
                ipc.AppControlReceived += ac => win.Dispatcher.BeginInvoke(new Action(() => win.HandleAppControl(ac)));
                ipc.RunPlanReceived += rp => win.Dispatcher.BeginInvoke(new Action(() => win.HandleRunPlan(rp)));
                ipc.ComposeReceived += co => win.Dispatcher.BeginInvoke(new Action(() => win.HandleCompose(co)));
                ipc.LiveCaptionReceived += cap => win.Dispatcher.BeginInvoke(new Action(() => win.ApplyLiveCaption(cap)));
                ipc.SettingsSnapshotReceived += snap => win.Dispatcher.BeginInvoke(new Action(() => {
                    settingsWin.ApplySettingsSnapshot(snap);
                    var hkRes = win.ApplyWakeHotkey(snap.WakeHotkey);
                    settingsWin.ApplyHotkeyResultFeedback(hkRes);
                }));
                settingsWin.WakeHotkeyChangeRequested += mode => win.ApplyWakeHotkey(mode);
                ipc.CloudModelsReceived += cm => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyCloudModels(cm)));
                ipc.CloudTestReceived += ct => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyCloudTest(ct)));
                ipc.AsrTestReceived += at => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyAsrTest(at)));
                ipc.EnrollStatusReceived += es => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyEnrollStatus(es)));
                ipc.CmdEnrollStatusReceived += cs => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyCmdEnrollStatus(cs)));
                ipc.OwnerVoiceStatusReceived += o => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyOwnerVoiceStatus(o)));
                ipc.OwnerVoiceTestReceived += o => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyOwnerVoiceTest(o)));
                ipc.VoiceAbReceived += o => win.Dispatcher.BeginInvoke(new Action(() => settingsWin.ApplyVoiceAb(o)));

                ipc.Start(true);

                SetupTray(ipc, settingsWin, app);
                app.Exit += (s, e) => {
                    settingsWin.AllowRealClose = true;
                    weType.ReleaseHold("app_exit");
                    if (_tray != null) { _tray.Visible = false; _tray.Dispose(); }
                    UiLogger.Info("App", "OrcaVoice v7.1.0 exited cleanly");
                };

                bool background = Array.Exists(args, a => string.Equals(a, "--background", StringComparison.OrdinalIgnoreCase));
                if (!background) {
                    string initTab = openEnroll ? "enroll" : "cloud";
                    var openTimer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(450) };
                    openTimer.Tick += (s, e) => {
                        openTimer.Stop();
                        settingsWin.ShowAndFocus(initTab);
                    };
                    openTimer.Start();
                }

                app.Run();
            }
            return 0;
        }

        private static void SetupTray(CoreIpcClient ipc, SettingsWindow settingsWin, Application app) {
            System.Drawing.Icon trayIcon = System.Drawing.SystemIcons.Information;
            try {
                string icoPath = Path.Combine(AppDomain.CurrentDomain.BaseDirectory, "app-icon-xiaoka.ico");
                if (File.Exists(icoPath)) {
                    trayIcon = new System.Drawing.Icon(icoPath);
                }
            } catch (Exception ex) {
                UiLogger.Warn("Tray", "Failed to load app-icon-xiaoka.ico: " + ex.Message);
            }
            _tray = new Forms.NotifyIcon {
                Icon = trayIcon,
                Text = "小冰小冰 v7.1.0",
                Visible = true
            };
            var menu = new Forms.ContextMenuStrip();
            menu.Items.Add("查看待处理任务", null, (s, e) => ipc.SendCommand("check_needs_you"));
            menu.Items.Add(new Forms.ToolStripSeparator());
            menu.Items.Add("声音校准（录 3 遍）", null, (s, e) => settingsWin.Dispatcher.BeginInvoke(new Action(() => settingsWin.ShowAndFocus("enroll"))));
            menu.Items.Add("设置与云端模型", null, (s, e) => settingsWin.Dispatcher.BeginInvoke(new Action(() => settingsWin.ShowAndFocus("cloud"))));
            menu.Items.Add(new Forms.ToolStripSeparator());
            menu.Items.Add("呼出语音", null, (s, e) => ipc.SendCommand("wake_hotkey"));
            menu.Items.Add("刷新机器人列表", null, (s, e) => ipc.SendCommand("refresh_bots"));
            menu.Items.Add(new Forms.ToolStripSeparator());
            menu.Items.Add("退出程序", null, (s, e) => {
                settingsWin.AllowRealClose = true;
                app.Shutdown();
            });
            _tray.ContextMenuStrip = menu;
            _tray.MouseClick += (s, e) => {
                if (e.Button == Forms.MouseButtons.Left) {
                    settingsWin.Dispatcher.BeginInvoke(new Action(() => settingsWin.ShowAndFocus("enroll")));
                }
            };
        }

        /// <summary>
        /// Gate 2 (CE-5 & AC-3): Real Core + UI TCP 18742 test of:
        /// 1) CommandPalette keeps foreground unchanged (no-activate)
        /// 2) Real WeType Win32 window probe (`wetype.flutter.setting` / "语音输入")
        /// 3) Simulated WeType unavailability -> automatic retry -> <1.5s FallbackLocalAsr signal to Core!
        /// </summary>
        private static int RunGate2WeTypeLive() {
            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            string reportPath = Path.Combine(Path.GetTempPath(), "orcavoice_v6_gate2_report.txt");
            var lines = new List<string>();
            bool ok = true;

            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            string coreExe = Path.Combine(baseDir, "orcavoice-core.exe");
            IntPtr fgInitial = BubbleWindow.GetForegroundWindow();
            lines.Add("initial_fg=0x" + fgInitial.ToString("X"));

            using (var weType = new WeTypeController())
            using (var ipc = new CoreIpcClient(coreExe, 18742, true)) {
                var win = new BubbleWindow(ipc, weType);
                win.Visibility = Visibility.Collapsed;
                win.Show();
                win.Visibility = Visibility.Collapsed;

                string latestChannel = "";
                string latestState = "";
                DateTime fallbackStart = DateTime.MinValue;
                int fallbackElapsedMs = -1;

                ipc.StateReceived += st => win.Dispatcher.BeginInvoke(new Action(() => {
                    latestState = st.State;
                    win.ApplyState(st);
                }));
                ipc.DictationChannelReceived += dc => win.Dispatcher.BeginInvoke(new Action(() => {
                    latestChannel = dc.Channel;
                    win.ApplyDictationChannel(dc.Channel, dc.Message);
                    if (dc.Channel == "fallback_local_asr" && fallbackStart != DateTime.MinValue && fallbackElapsedMs < 0) {
                        fallbackElapsedMs = (int)(DateTime.UtcNow - fallbackStart).TotalMilliseconds;
                    }
                }));
                ipc.ReleaseWetypeReceived += rw => win.Dispatcher.BeginInvoke(new Action(() => win.OnReleaseWetypeRequested(rw)));

                ipc.Start(false); // Connect to live running Core on 18742!

                int phase = 0;
                int waitTicks = 0;
                var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(50) };
                timer.Tick += (s, e) => {
                    waitTicks++;
                    if (phase == 0) {
                        if (!ipc.IsConnected || ipc.CoreProtocolVersion == 0) {
                            if (waitTicks > 100) {
                                lines.Add("FAIL: could not connect to live Core on 127.0.0.1:18742");
                                ok = false;
                                timer.Stop();
                                win.Close();
                                app.Shutdown();
                            }
                            return;
                        }
                        lines.Add("connected_proto=" + ipc.CoreProtocolVersion + " core_ver=" + ipc.CoreVersion);
                        if (ipc.CoreProtocolVersion != CoreIpcClient.ExpectedProtocolVersion) ok = false;
                        ipc.SendCommand("wake_hotkey");
                        phase = 1;
                        waitTicks = 0;
                    } else if (phase == 1) {
                        if (latestState != "command_palette" && waitTicks < 60) return;
                        IntPtr fgPal = BubbleWindow.GetForegroundWindow();
                        bool palNoAct = win.IsNoActivateActive;
                        lines.Add("palette_state=" + latestState + " fg_unchanged=" + (fgPal == fgInitial) + " no_activate=" + palNoAct);
                        if (latestState != "command_palette" || fgPal != fgInitial || !palNoAct) ok = false;

                        // Part 1: Real WeType probe (normal mode)
                        Environment.SetEnvironmentVariable("ORCAVOICE_SIMULATE_WETYPE_UNAVAILABLE", null);
                        latestChannel = "";
                        ipc.SendSelectBot(1);
                        phase = 2;
                        waitTicks = 0;
                    } else if (phase == 2) {
                        if (string.IsNullOrEmpty(latestChannel) && waitTicks < 48) return;
                        bool winVis = WeTypeController.IsWeTypeVoiceWindowVisible();
                        lines.Add("real_probe_channel=" + latestChannel + " wetype_win_visible=" + winVis + " dict_focused=" + win.IsDictationBoxFocused);
                        if (latestChannel != "wetype_active" && latestChannel != "fallback_local_asr") ok = false;

                        // Return to CommandPalette then test Part 2: Forced WeType unavailable -> <1.5s FallbackLocalAsr!
                        ipc.SendCommand("manual_close");
                        phase = 3;
                        waitTicks = 0;
                    } else if (phase == 3) {
                        if (waitTicks < 10) return;
                        Environment.SetEnvironmentVariable("ORCAVOICE_SIMULATE_WETYPE_UNAVAILABLE", "1");
                        ipc.SendCommand("wake_hotkey");
                        phase = 4;
                        waitTicks = 0;
                    } else if (phase == 4) {
                        if (latestState != "command_palette" && waitTicks < 40) return;
                        latestChannel = "";
                        fallbackStart = DateTime.UtcNow;
                        fallbackElapsedMs = -1;
                        ipc.SendSelectBot(1);
                        phase = 5;
                        waitTicks = 0;
                    } else if (phase == 5) {
                        if (latestChannel != "fallback_local_asr" && waitTicks < 50) return;
                        lines.Add("simulated_unavail_channel=" + latestChannel + " fallback_elapsed_ms=" + fallbackElapsedMs);
                        if (latestChannel != "fallback_local_asr" || fallbackElapsedMs <= 0 || fallbackElapsedMs >= 1500) ok = false;
                        Environment.SetEnvironmentVariable("ORCAVOICE_SIMULATE_WETYPE_UNAVAILABLE", null);
                        ipc.SendCommand("manual_close");
                        phase = 6;
                        waitTicks = 0;
                    } else if (phase == 6) {
                        if (waitTicks < 10) return;
                        bool lctrlDown = (GetAsyncKeyState(0xA2) & 0x8000) != 0;
                        bool lwinDown = (GetAsyncKeyState(0x5B) & 0x8000) != 0;
                        lines.Add("keys_clean=" + (!lctrlDown && !lwinDown));
                        if (lctrlDown || lwinDown) ok = false;
                        lines.Add("GATE2_PASS=" + ok);
                        timer.Stop();
                        File.WriteAllLines(reportPath, lines, new UTF8Encoding(false));
                        win.Close();
                        app.Shutdown();
                    }
                };
                timer.Start();
                app.Run();
            }
            return ok ? 0 : 2;
        }

        /// <summary>
        /// Gate 4 (CE-7 & AC-4):
        /// - Full Markdown matrix: table, **`*.log` *斜体***, balanced-parens link, ##### h5, ~~del~~, - [x], ![img]
        /// - Multi-decision Needs-You card (2 decisions + multi=true badge)
        /// - BotsRefreshed state update -> 0px scroll drift!
        /// - Foreground unchanged + zero global Esc hijack!
        /// </summary>
        private static int RunGate4UiMarkdown() {
            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            string reportPath = Path.Combine(Path.GetTempPath(), "orcavoice_v6_gate4_report.txt");
            var lines = new List<string>();
            bool ok = true;

            string complexMd =
                "##### 五级标题验收\n"
                + "请核查 **`*.log` *斜体*** 以及 ~~旧逻辑~~ 和 [发布文档](https://example.com/doc_(v6))，附 ![预览图](a.png)。\n"
                + "- [x] 已完成音频 12x 校准与 VAD 解耦\n"
                + "- [ ] 待真机复核\n\n"
                + "| 风险域 | 修复结果 | 延迟 |\n"
                + "|---|---|---|\n"
                + "| 音频唤醒 | **12/12 命中** | `38ms` |\n"
                + "| WeType 兜底 | `SenseVoiceSmall` | `<1.5s` |\n\n"
                + "### 长正文滚动区验证\n"
                + "第 1 段补充背景说明，用于确保卡片内部 ScrollViewer 具备足够的滚动高度以测试 200px 偏移稳定性。\n"
                + "第 2 段补充背景说明，验证在后台机器人列表刷新时 DOM 不会重建且滚动条不会跳回顶部。\n"
                + "第 3 段补充背景说明，包含长内联代码 `%LOCALAPPDATA%\\OrcaVoice\\models\\sensevoice-small\\model.int8.onnx` 折行测试。\n"
                + "第 4 段补充背景说明，确认多决策展示清晰。\n"
                + "第 5 段补充背景说明。\n"
                + "第 6 段补充背景说明。\n"
                + "第 7 段补充背景说明。\n"
                + "第 8 段补充背景说明。\n"
                + "第 9 段补充背景说明。\n"
                + "第 10 段补充背景说明。\n";

            var item = new NeedsYouItemDto {
                Environment = "local",
                HostLabel = "本机",
                BotName = "主助理",
                HighRisk = false,
                Number = 60,
                EventId = "ev_v6_gate4",
                Title = "小冰小冰 v6.3 富文本与多决策联合验收",
                Context = complexMd,
                Prompt = "是否允许进入最终封板验收？",
                Multi = false,
                Options = new List<NeedsYouOptionDto> {
                    new NeedsYouOptionDto { Index = 1, Label = "确认通过并封板", Detail = "进入独立盲审阶段", Recommended = true },
                    new NeedsYouOptionDto { Index = 2, Label = "继续微调细节", Detail = "暂缓封板", Recommended = false }
                },
                Decisions = new List<NeedsYouDecisionDto> {
                    new NeedsYouDecisionDto {
                        Question = "是否允许进入最终封板验收？",
                        Multi = false,
                        Options = new List<NeedsYouOptionDto> {
                            new NeedsYouOptionDto { Index = 1, Label = "确认通过并封板", Detail = "进入独立盲审阶段", Recommended = true },
                            new NeedsYouOptionDto { Index = 2, Label = "继续微调细节", Detail = "暂缓封板", Recommended = false }
                        }
                    },
                    new NeedsYouDecisionDto {
                        Question = "需要同步推送哪些渠道？（多选）",
                        Multi = true,
                        Options = new List<NeedsYouOptionDto> {
                            new NeedsYouOptionDto { Index = 1, Label = "本地日志归档" },
                            new NeedsYouOptionDto { Index = 2, Label = "桌面状态胶囊" }
                        }
                    }
                }
            };

            IntPtr fgInitial = BubbleWindow.GetForegroundWindow();
            var win = new BubbleWindow(null, null);
            win.Visibility = Visibility.Collapsed;
            win.Show();
            win.Visibility = Visibility.Collapsed;

            int step = 0;
            double scrollBefore = 0;
            var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(220) };
            timer.Tick += (s, e) => {
                step++;
                if (step == 1) {
                    win.ApplyState(new StateDto {
                        State = "reviewing_needs_you",
                        Epoch = 10,
                        NeedsYouItems = new List<NeedsYouItemDto> { item },
                        NeedsYouIndex = 0,
                        FailedHosts = new List<string> { "Workstation-B" }
                    });
                } else if (step == 2) {
                    string rendered = win.ExtractNeedsYouRenderedText();
                    bool leaked = rendered.Contains("#####") || rendered.Contains("**") || rendered.Contains("~~")
                        || rendered.Contains("`") || rendered.Contains("|---|") || rendered.Contains("![")
                        || rendered.Contains("](") || rendered.Contains("- [x]");
                    int decCount = win.RenderedDecisionCardCount;
                    lines.Add("md_raw_leaked=" + leaked + " decision_cards=" + decCount);
                    if (leaked || decCount != 2) ok = false;

                    // Scroll down and verify BotsRefreshed (same epoch, updated Bots list) causes 0px drift!
                    win.SetNeedsYouScrollOffset(140.0);
                    win.UpdateLayout();
                    scrollBefore = win.NeedsYouScrollOffset;

                    win.ApplyState(new StateDto {
                        State = "reviewing_needs_you",
                        Epoch = 10,
                        NeedsYouItems = new List<NeedsYouItemDto> { item },
                        NeedsYouIndex = 0,
                        Bots = new List<BotDto> { new BotDto { Index = 1, Name = "主助理", LocationLabel = "本机" } },
                        FailedHosts = new List<string> { "Workstation-B" }
                    });
                } else if (step == 3) {
                    double scrollAfter = win.NeedsYouScrollOffset;
                    double drift = Math.Abs(scrollAfter - scrollBefore);
                    IntPtr fgNow = BubbleWindow.GetForegroundWindow();
                    bool fgSame = (fgNow == fgInitial);
                    // Also test monotonic epoch guard: older epoch=9 must be ignored!
                    win.ApplyState(new StateDto { State = "command_palette", Epoch = 9 });
                    bool epochGuarded = (win.CurrentState.State == "reviewing_needs_you" && win.CurrentState.Epoch == 10);

                    // OS-level proof (CE-7): global VK_ESCAPE is NOT hijacked while Needs-You card is visible!
                    bool escFree = RegisterHotKey(IntPtr.Zero, 9998, 0x4000, 0x1B);
                    if (escFree) UnregisterHotKey(IntPtr.Zero, 9998);

                    lines.Add(string.Format("scroll_before={0:0.0} scroll_after={1:0.0} drift={2:0.0}", scrollBefore, scrollAfter, drift));
                    lines.Add("fg_unchanged=" + fgSame + " no_activate=" + win.IsNoActivateActive + " epoch_guarded=" + epochGuarded + " global_esc_free=" + escFree);
                    if (scrollBefore < 20 || drift > 0.5 || !fgSame || !win.IsNoActivateActive || !epochGuarded || !escFree) ok = false;

                    // CE-V612-4: Verify ReviewingNeedsYou voice scroll ("top", "down", "bottom") really moves ScrollViewer!
                    win.OnScrollNeedsYou("top");
                    win.UpdateLayout();
                    double nyTop = win.NeedsYouScrollOffset;
                    win.OnScrollNeedsYou("down");
                    win.UpdateLayout();
                    double nyDown = win.NeedsYouScrollOffset;
                    win.OnScrollNeedsYou("bottom");
                    win.UpdateLayout();
                    double nyBottom = win.NeedsYouScrollOffset;
                    bool nyScrollOk = (nyTop <= 1.0 && nyDown > nyTop + 20.0 && nyBottom >= nyDown);
                    lines.Add(string.Format("ny_scroll top={0:0.0} down={1:0.0} bottom={2:0.0} ok={3}", nyTop, nyDown, nyBottom, nyScrollOk));
                    if (!nyScrollOk) ok = false;

                    // T4 (v6.0.1 Bug 4): Explicit 1-based visual row click assertion on CommandPalette & ChoosingBot
                    // + High-risk amber receipt ("需说「确认发送」") and warning banner visibility!
                    var t4Bots = new List<BotDto> {
                        new BotDto { Index = 1, Name = "主助理", LocationLabel = "本机", HighRisk = false },
                        new BotDto { Index = 2, Name = "OpsBot", LocationLabel = "Remote-Server", HighRisk = true }
                    };
                    var clickedIndices = new List<int>();
                    var openedIndices = new List<int>();
                    win.TestBotSelectHook = idx => clickedIndices.Add(idx);
                    win.TestBotOpenHook = idx => openedIndices.Add(idx);

                    win.ApplyState(new StateDto { State = "command_palette", Epoch = 11, Bots = t4Bots });
                    win.UpdateLayout();
                    bool palC1 = win.ClickVisualBotRowForTest(true, 1);
                    bool palC2 = win.ClickVisualBotRowForTest(true, 2);
                    bool palOpen2 = win.ClickVisualPaletteOpenForTest(2);

                    win.ApplyState(new StateDto { State = "choosing_bot", Epoch = 12, PendingPrompt = "发个嗨", Bots = t4Bots });
                    win.UpdateLayout();
                    bool chC1 = win.ClickVisualBotRowForTest(false, 1);
                    bool chC2 = win.ClickVisualBotRowForTest(false, 2);

                    bool t4ClicksOk = palC1 && palC2 && palOpen2 && chC1 && chC2
                        && clickedIndices.Count == 4
                        && clickedIndices[0] == 1 && clickedIndices[1] == 2
                        && clickedIndices[2] == 1 && clickedIndices[3] == 2
                        && openedIndices.Count == 1 && openedIndices[0] == 2;
                    string bot1Name = t4Bots.Find(b => b.Index == clickedIndices[2]).Name;
                    string bot2Name = t4Bots.Find(b => b.Index == clickedIndices[3]).Name;

                    win.ApplyState(new StateDto {
                        State = "preview_confirm",
                        Epoch = 13,
                        PendingPrompt = "发个嗨",
                        SelectedBot = t4Bots[1],
                        StatusHint = "生产环境请说「确认发送」或点击按钮",
                        Bots = t4Bots
                    });
                    win.ApplyLiveCaption(new LiveCaptionDto {
                        Text = "发送",
                        IsFinal = true,
                        MatchedAction = "需说「确认发送」",
                        HighlightIndex = -2
                    });
                    bool hrWarnOk = win.IsPreviewWarnBannerVisible && win.ActivePreviewReceiptText == "需说「确认发送」";
                    // P1-4: Verify strict Orca bot window title prefix boundary (prevent "助理" matching "主助理")
                    bool titleBoundaryOk = !BubbleWindow.MatchesOrcaBotWindowTitle("主助理 — Orca", "助理")
                        && !BubbleWindow.MatchesOrcaBotWindowTitle("◌ 主助理 — Orca", "助理")
                        && BubbleWindow.MatchesOrcaBotWindowTitle("助理 (env-workstation-b) — Orca", "助理")
                        && BubbleWindow.MatchesOrcaBotWindowTitle("◌ 主助理 — Orca", "主助理")
                        && BubbleWindow.MatchesOrcaBotWindowTitle("开发助手 — Orca", "开发助手");
                    lines.Add(string.Format("t4_clicks_ok={0} row1={1} row2={2} hr_amber_warn_ok={3} title_boundary_ok={4}", t4ClicksOk, bot1Name, bot2Name, hrWarnOk, titleBoundaryOk));
                    if (!t4ClicksOk || bot1Name != "主助理" || bot2Name != "OpsBot" || !hrWarnOk || !titleBoundaryOk) ok = false;

                    lines.Add("GATE4_PASS=" + ok);
                    File.WriteAllLines(reportPath, lines, new UTF8Encoding(false));
                    timer.Stop();
                    win.Close();
                    app.Shutdown();
                }
            };
            timer.Start();
            app.Run();
            return ok ? 0 : 2;
        }

        /// <summary>
        /// Gate 5 (CE-8): Core crash auto-restart & reconnect test.
        /// Kills live `orcavoice-core`, verifies CoreIpcClient detects exit, auto-respawns Core, and reconnects!
        /// </summary>
        private static int RunGate5Resilience() {
            string reportPath = Path.Combine(Path.GetTempPath(), "orcavoice_v6_gate5_report.txt");
            var lines = new List<string>();
            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            string coreExe = Path.Combine(baseDir, "orcavoice-core.exe");
            bool ok = false;

            using (var ipc = new CoreIpcClient(coreExe, 18742, true)) {
                ipc.Start(true);
                int waited = 0;
                while (!ipc.IsConnected && waited < 6000) { Thread.Sleep(150); waited += 150; }
                lines.Add("initial_connected=" + ipc.IsConnected + " waited_ms=" + waited);
                if (ipc.IsConnected) {
                    foreach (var p in Process.GetProcessesByName("orcavoice-core")) {
                        try { p.Kill(); p.WaitForExit(2000); lines.Add("killed_core_pid=" + p.Id); } catch { }
                    }
                    Thread.Sleep(500);
                    int recWait = 0;
                    while (!ipc.IsConnected && recWait < 10000) { Thread.Sleep(200); recWait += 200; }
                    var alive = Process.GetProcessesByName("orcavoice-core");
                    lines.Add("recovered_connected=" + ipc.IsConnected + " rec_ms=" + recWait + " core_count=" + alive.Length);
                    ok = ipc.IsConnected && alive.Length >= 1;
                }
            }
            lines.Add("GATE5_RESILIENCE_PASS=" + ok);
            File.WriteAllLines(reportPath, lines, new UTF8Encoding(false));
            return ok ? 0 : 2;
        }

        /// <summary>
        /// Captures the 4 required steady-state 150% DPI native screenshots (connected to real Core when running).
        /// </summary>
        private static int RunCaptureV6Shots(string dir) {
            Directory.CreateDirectory(dir);
            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            string baseDir = AppDomain.CurrentDomain.BaseDirectory;
            string coreExe = Path.Combine(baseDir, "orcavoice-core.exe");

            using (var ipc = new CoreIpcClient(coreExe, 18742, true)) {
                var win = new BubbleWindow(ipc, null);
                win.Visibility = Visibility.Collapsed;
                win.Show();
                win.Visibility = Visibility.Collapsed;
                var settingsWin = new SettingsWindow(ipc);

                SettingsSnapshotDto lastSnap = null;
                List<BotDto> liveBots = new List<BotDto> {
                    new BotDto { Index = 1, Name = "主助理", LocationLabel = "本机", HighRisk = false },
                    new BotDto { Index = 2, Name = "OpsBot", LocationLabel = "Remote-Server", HighRisk = true },
                    new BotDto { Index = 3, Name = "研究助手", LocationLabel = "Workstation-B", HighRisk = false },
                    new BotDto { Index = 4, Name = "运维助手", LocationLabel = "Workstation-B", HighRisk = true },
                    new BotDto { Index = 5, Name = "开发助手", LocationLabel = "Workstation-B", HighRisk = false },
                    new BotDto { Index = 6, Name = "助理", LocationLabel = "Workstation-B", HighRisk = false }
                };
                ipc.StateReceived += st => win.Dispatcher.BeginInvoke(new Action(() => {
                    if (st.Bots != null && st.Bots.Count > 0) liveBots = st.Bots;
                }));
                ipc.SettingsSnapshotReceived += snap => win.Dispatcher.BeginInvoke(new Action(() => {
                    lastSnap = snap;
                    settingsWin.ApplySettingsSnapshot(snap);
                }));
                ipc.Start(false);

                int step = 0;
                var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(550) };
                timer.Tick += (s, e) => {
                    step++;
                    if (step == 1) {
                        // Shot 1: CommandPalette no-activate baseline with right-side pure-text "打开" pills
                        win.ApplyState(new StateDto {
                            State = "command_palette",
                            Epoch = 101,
                            Bots = liveBots
                        });
                        win.ApplyLiveCaption(new LiveCaptionDto {
                            Text = "打开开发助手",
                            IsFinal = true,
                            MatchedAction = "正在打开 开发助手",
                            HighlightIndex = 5,
                            SpeechActive = true,
                            RmsLevel = 0.68
                        });
                    } else if (step == 2) {
                        win.CaptureScreenshot(Path.Combine(dir, "1_command_palette_open_btn.png"));
                        win.CaptureScreenshot(Path.Combine(dir, "1_command_palette_noactivate.png"));

                        // Shot 2: Listening state with FallbackLocalAsr amber pill & real target badge
                        win.ApplyState(new StateDto {
                            State = "listening",
                            Epoch = 102,
                            SelectedBot = liveBots[0],
                            WetypeActive = false,
                            DictationChannel = "fallback_local_asr",
                            DictationChannelNote = "本机语音识别中",
                            LiveText = "帮我核对一下今天双机复盘数据",
                            StatusHint = "微信语音未弹起，已自动切换本机 SenseVoiceSmall 识别（说完停顿 1.8 秒上屏）"
                        });
                        win.ApplyLevels(new double[] { 0.35, 0.62, 0.86, 0.94, 0.78, 0.55, 0.30 });
                    } else if (step == 3) {
                        win.CaptureScreenshot(Path.Combine(dir, "2_listening_wetype_and_fallback.png"));

                        // Shot 3: 740px eye-level Needs-You rich table + nested styles + multi-decision + live caption
                        var ny = new NeedsYouItemDto {
                            Environment = "local",
                            HostLabel = "本机",
                            BotName = "主助理",
                            HighRisk = false,
                            Number = 60,
                            EventId = "ev_v6_shot",
                            Title = "小冰小冰 v6.3 确定性正式版验收",
                            Context = "##### 核心修复与实测摘要\n"
                                + "已消除 **`18x` 过放大削波** 与 **`*.log` *斜体*** 解析缺陷，支持 ~~旧版假绿~~ 全链路真机探测与 [工程契约](https://example.com/docs/contract)。\n"
                                + "- [x] 音频 12x 校准 + 6x 低增益 VAD 解耦\n"
                                + "- [x] 256ms 预卷 + 640ms 尾静音冲刷\n\n"
                                + "| 验收闸门 | 实测结果 | 状态 |\n"
                                + "|---|---|---|\n"
                                + "| Gate 1 音频唤醒 & 口令 | 12/12 唤醒 · 8/8 口令 | **PASS** |\n"
                                + "| Gate 2 WeType 探活 & 兜底 | Win32 探针 + `SenseVoiceSmall` | **PASS** |",
                            Prompt = "是否按当前 v6.0 正式版放行上线？",
                            Options = new List<NeedsYouOptionDto> {
                                new NeedsYouOptionDto { Index = 1, Label = "确认放行上线", Detail = "进入独立代码盲审与真机 QA", Recommended = true },
                                new NeedsYouOptionDto { Index = 2, Label = "补充更多测试", Detail = "继续留在本机联调", Recommended = false }
                            },
                            Decisions = new List<NeedsYouDecisionDto> {
                                new NeedsYouDecisionDto { Question = "是否按当前 v6.0 正式版放行上线？", Multi = false },
                                new NeedsYouDecisionDto {
                                    Question = "需要保留哪些常驻观测项？",
                                    Multi = true,
                                    Options = new List<NeedsYouOptionDto> {
                                        new NeedsYouOptionDto { Index = 1, Label = "结构化 JSONL 指标" },
                                        new NeedsYouOptionDto { Index = 2, Label = "DTW 拒杀原因日志" }
                                    }
                                }
                            }
                        };
                        win.ApplyState(new StateDto {
                            State = "reviewing_needs_you",
                            Epoch = 103,
                            NeedsYouItems = new List<NeedsYouItemDto> { ny },
                            NeedsYouIndex = 0
                        });
                        win.ApplyLiveCaption(new LiveCaptionDto {
                            Text = "往下翻",
                            IsFinal = true,
                            MatchedAction = "向下滚动",
                            HighlightIndex = -1,
                            SpeechActive = true,
                            RmsLevel = 0.62
                        });
                    } else if (step == 4) {
                        win.CaptureScreenshot(Path.Combine(dir, "3_needs_you_rich_table_caption.png"));
                        win.ApplyState(new StateDto { State = "standby", Epoch = 104 });

                        // Shot 4: Clean SettingsWindow (non-TOOLWINDOW, hotkey status + 3-pass profile intact)
                        if (lastSnap == null) {
                            settingsWin.ApplySettingsSnapshot(new SettingsSnapshotDto {
                                WakeWord = "小冰小冰",
                                Enrolled = true,
                                EnrolledCount = 3,
                                DtwThreshold = 0.63,
                                KwsSelfCheckHits = 3,
                                WakeHotkey = "ctrl_alt_space"
                            });
                        }
                        settingsWin.ShowAndFocus("enroll");
                        settingsWin.ApplyHotkeyResultFeedback(new HotkeyApplyResult {
                            Ok = true,
                            Mode = "ctrl_alt_space",
                            Message = "已生效：Ctrl+Alt+Space（无冲突）"
                        });
                    } else if (step == 5) {
                        settingsWin.CaptureScreenshot(Path.Combine(dir, "4_settings_v6_clean.png"));
                        settingsWin.AllowRealClose = true;
                        settingsWin.Close();
                        win.Close();
                        timer.Stop();
                        app.Shutdown();
                    }
                };
                timer.Start();
                app.Run();
            }
            return 0;
        }

        /// <summary>
        /// CE-V611-2: Live real-Orca in-place switch (0 new windows!) across dynamically discovered bots + real page scroll!
        /// </summary>
        private static int RunV611InplaceLive() {
            string reportPath = Path.Combine(Path.GetTempPath(), "orcavoice_v611_inplace_report.txt");
            var lines = new List<string>();
            bool ok = true;

            int nBefore;
            string wsBefore;
            bool listOk = OrcaMainWindowBridge.QueryWindowListSummary(2000, out nBefore, out wsBefore);
            lines.Add(string.Format("before_ok={0} win_before={1} ws_before={2}", listOk, nBefore, wsBefore));
            if (!listOk || nBefore < 1) ok = false;

            var botNames = OrcaMainWindowBridge.QueryAvailableBotNames(3000);
            if (botNames.Count == 0) {
                lines.Add("no_bots_found=true");
                ok = false;
            } else {
                string prevWs = null;
                int limit = Math.Min(3, botNames.Count);
                for (int i = 0; i < limit; i++) {
                    string name = botNames[i];
                    var r = OrcaMainWindowBridge.SwitchBotInPlace(name);
                    lines.Add(string.Format("switch[{0}] bot={1} ok={2} status={3} wins={4}->{5} ws={6} detail={7}",
                        i, name, r.Ok, r.Status, r.WindowCountBefore, r.WindowCountAfter, r.ActiveWorkspace, r.Detail));
                    if (!r.Ok || r.WindowCountAfter != nBefore) ok = false;
                    if (prevWs != null && !string.IsNullOrEmpty(r.ActiveWorkspace) && r.ActiveWorkspace == prevWs) ok = false;
                    prevWs = r.ActiveWorkspace;
                }
            }

            // Real full-page scroll up, down, and scroll_bottom (v6.1.2) on live chat container
            var scUp = OrcaMainWindowBridge.ScrollChatPage("up");
            lines.Add(string.Format("scroll_up ok={0} status={1} pct={2}->{3} detail={4}",
                scUp.Ok, scUp.Status, scUp.ScrollBeforePct, scUp.ScrollAfterPct, scUp.Detail));
            var scDown = OrcaMainWindowBridge.ScrollChatPage("down");
            lines.Add(string.Format("scroll_down ok={0} status={1} pct={2}->{3} detail={4}",
                scDown.Ok, scDown.Status, scDown.ScrollBeforePct, scDown.ScrollAfterPct, scDown.Detail));
            var scUp2 = OrcaMainWindowBridge.ScrollChatPage("up");
            var scBot = OrcaMainWindowBridge.ScrollChatPage("bottom");
            lines.Add(string.Format("scroll_bottom ok={0} status={1} pct={2}->{3} detail={4}",
                scBot.Ok, scBot.Status, scBot.ScrollBeforePct, scBot.ScrollAfterPct, scBot.Detail));
            bool scrollMoved = (Math.Abs(scUp.ScrollAfterPct - scUp.ScrollBeforePct) > 0.1)
                || (Math.Abs(scDown.ScrollAfterPct - scDown.ScrollBeforePct) > 0.1);
            bool bottomOk = scBot.Ok && scBot.ScrollAfterPct >= 95.0 && scUp2.Ok;
            lines.Add("scroll_moved=" + scrollMoved + " scroll_bottom_ok=" + bottomOk);
            if (!scUp.Ok || !scDown.Ok || !scrollMoved || !bottomOk) ok = false;

            int nFinal;
            string wsFinal;
            OrcaMainWindowBridge.QueryWindowListSummary(2000, out nFinal, out wsFinal);
            lines.Add(string.Format("final_wins={0} zero_new_windows={1} ws_final={2}", nFinal, nFinal == nBefore, wsFinal));
            if (nFinal != nBefore) ok = false;

            lines.Add("V611_INPLACE_LIVE_PASS=" + ok);
            File.WriteAllLines(reportPath, lines, new UTF8Encoding(false));
            return ok ? 0 : 2;
        }

        private static int RunCaptureV611ReadingShot(string pngPath) {
            Directory.CreateDirectory(Path.GetDirectoryName(pngPath));
            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            var win = new BubbleWindow(null, null);
            win.Visibility = Visibility.Collapsed;
            win.Show();
            win.Visibility = Visibility.Collapsed;

            int step = 0;
            var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(350) };
            timer.Tick += (s, e) => {
                step++;
                if (step == 1) {
                    win.ApplyState(new StateDto {
                        State = "reading_orca_chat",
                        Epoch = 201,
                        ReadingBot = new BotDto { Index = 5, Name = "开发助手", LocationLabel = "Workstation-B", HighRisk = false }
                    });
                    win.ApplyLevels(new double[] { 0.32, 0.58, 0.84, 0.62, 0.36, 0.20, 0.20 });
                    win.ApplyLiveCaption(new LiveCaptionDto {
                        Text = "往下滚",
                        IsFinal = true,
                        MatchedAction = "已向下翻页",
                        HighlightIndex = -1,
                        SpeechActive = true,
                        RmsLevel = 0.62
                    });
                } else if (step == 2) {
                    win.CaptureScreenshot(pngPath);
                    timer.Stop();
                    win.Close();
                    app.Shutdown();
                }
            };
            timer.Start();
            app.Run();
            return 0;
        }

        private static int RunCaptureV612Shots(string dir) {
            Directory.CreateDirectory(dir);
            var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
            var win = new BubbleWindow(null, null);
            win.Visibility = Visibility.Collapsed;
            win.Show();
            win.Visibility = Visibility.Collapsed;
            var settingsWin = new SettingsWindow(null);

            var bots = new List<BotDto> {
                new BotDto { Index = 1, Name = "主助理", LocationLabel = "本机", HighRisk = false },
                new BotDto { Index = 2, Name = "OpsBot", LocationLabel = "Remote-Server", HighRisk = true },
                new BotDto { Index = 3, Name = "研究助手", LocationLabel = "Workstation-B", HighRisk = false },
                new BotDto { Index = 4, Name = "运维助手", LocationLabel = "Workstation-B", HighRisk = true },
                new BotDto { Index = 5, Name = "开发助手", LocationLabel = "Workstation-B", HighRisk = false },
                new BotDto { Index = 6, Name = "助理", LocationLabel = "Workstation-B", HighRisk = false }
            };

            int step = 0;
            var timer = new DispatcherTimer { Interval = TimeSpan.FromMilliseconds(420) };
            timer.Tick += (s, e) => {
                step++;
                if (step == 1) {
                    // Shot 1: v6.1.2 Reading Bar (上页 | 下页 | 到底 | 切机器人 | 说话 | 关闭)
                    win.ApplyState(new StateDto {
                        State = "reading_orca_chat",
                        Epoch = 301,
                        ReadingBot = bots[4]
                    });
                    win.ApplyLevels(new double[] { 0.34, 0.62, 0.88, 0.66, 0.38, 0.20, 0.20 });
                    win.ApplyLiveCaption(new LiveCaptionDto {
                        Text = "下",
                        IsFinal = true,
                        MatchedAction = "已向下翻页",
                        HighlightIndex = -1,
                        SpeechActive = true,
                        RmsLevel = 0.65
                    });
                } else if (step == 2) {
                    win.CaptureScreenshot(Path.Combine(dir, "1_reading_bar_v612.png"));
                    // Shot 2: ChoosingBotToOpen numbered 1..6 picker card
                    win.ApplyState(new StateDto {
                        State = "choosing_bot_to_open",
                        Epoch = 302,
                        Bots = bots
                    });
                    win.ApplyLiveCaption(new LiveCaptionDto {
                        Text = "第五个",
                        IsFinal = true,
                        MatchedAction = "已选中 5",
                        HighlightIndex = 5,
                        SpeechActive = true,
                        RmsLevel = 0.72
                    });
                } else if (step == 3) {
                    win.CaptureScreenshot(Path.Combine(dir, "2_switch_bot_picker_v612.png"));
                    win.ApplyState(new StateDto { State = "standby", Epoch = 303 });

                    // Shot 3: SettingsWindow 12-command personal calibration grid
                    settingsWin.ApplySettingsSnapshot(new SettingsSnapshotDto {
                        WakeWord = "小冰小冰",
                        Enrolled = true,
                        EnrolledCount = 3,
                        DtwThreshold = 0.63,
                        KwsSelfCheckHits = 3,
                        WakeHotkey = "ctrl_alt_space"
                    });
                    settingsWin.ApplyCmdEnrollStatus(new CmdEnrollStatusDto {
                        Active = false,
                        EnrolledCount = 4,
                        Ok = true,
                        Hint = "已校准 4/10 个常用口令（左键单条录制/重录 · 右键清除）",
                        Items = new List<CmdEnrollItemDto> {
                            new CmdEnrollItemDto { Slug = "ord1", Label = "第一个", Enrolled = true, Takes = 2 },
                            new CmdEnrollItemDto { Slug = "ord2", Label = "第二个", Enrolled = true, Takes = 1 },
                            new CmdEnrollItemDto { Slug = "ord3", Label = "第三个", Enrolled = false },
                            new CmdEnrollItemDto { Slug = "ord4", Label = "第四个", Enrolled = false },
                            new CmdEnrollItemDto { Slug = "ord5", Label = "第五个", Enrolled = false },
                            new CmdEnrollItemDto { Slug = "ord6", Label = "第六个", Enrolled = false },
                            new CmdEnrollItemDto { Slug = "scroll_up", Label = "上", Enrolled = true, Takes = 1 },
                            new CmdEnrollItemDto { Slug = "scroll_down", Label = "下", Enrolled = true, Takes = 1 },
                            new CmdEnrollItemDto { Slug = "scroll_bottom", Label = "到底部", Enrolled = false },
                            new CmdEnrollItemDto { Slug = "switch_bot", Label = "切换机器人", Enrolled = false }
                        }
                    });
                    settingsWin.ShowAndFocus("enroll");
                    settingsWin.ScrollEnrollToCmdSectionForShot();
                } else if (step == 4) {
                    settingsWin.CaptureScreenshot(Path.Combine(dir, "3_settings_cmd_enroll_v612.png"));
                    settingsWin.AllowRealClose = true;
                    settingsWin.Close();
                    win.Close();
                    timer.Stop();
                    app.Shutdown();
                }
            };
            timer.Start();
            app.Run();
            return 0;
        }
    }
}
