# 「小卡同学（OrcaVoice v6.0）」确定性工程架构与规格契约

- **定位**：Windows 桌面常驻本地语音交互与 Orca 多机器人调度内核（Rust 音频/状态机核心 + C# WPF 无焦点毛玻璃浮窗）。
- **设计原则**：零云端音频上传、零全局 `Esc` 劫持、测试与生产共享唯一音频处理函数、全外部进程硬超时防卡死。

---

## 一、核心工程风险与确定性修复设计

| 风险场景 | 级联后果 | 确定性方案 | 不可破边界 |
|---|---|---|---|
| 1. 音频 AGC 过放大或 VAD 吃首音节 | 唤醒失灵且短口令字幕丢首字 | 保持 `12x` 校准一致增益 + 峰值限幅；VAD 用低增益（≤6x）解耦；命令态加 256ms 预卷 + 640ms 尾静音冲刷 | 严禁硬编码覆写 `agc_max_gain`；测试与生产共享唯一 `process_audio_frame` |
| 2. 微信语音焦点被前景锁 / 英文 HKL / 缺扫描码拦住 | 对空气说话却得到 `len=0` | `SendInput` 补硬件扫描码 `wScan` + 切中文 HKL `0x08040804` + Win32 探针实测 `wetype.flutter.setting` 可见性；500ms 未弹出重试 1 次，仍未弹出自动切本机 `SenseVoiceSmall` 兜底 | 绝不点亮假绿灯；收音链路三态显式呈现（`WeTypeActive / FallbackLocalAsr / Failed`） |
| 3. UI 崩溃/断连或远端配对主机休眠 | `wetype_release_requested` 永久死锁或 `LoadingNeedsYou` 无限卡死 | 所有非待命态与外部进程均有硬超时（`WetypeFinal` 3s / `run_orca list` 5s / `send` 10s / `Loading` 8s / `Sending` 12s）；单机离线优雅降级 | 任何单机离线/UI 断连不得锁死核心或丢失本机待办 |
| 4. 全局热键劫持或部分字幕抢跑误发 | 系统 `Esc` 失效；自言自语「确认一下」误发机器人 | 彻底移除全局 `RegisterHotKey(ESC)`；非输入浮窗保持 `WS_EX_NOACTIVATE`；流式 ASR 部分字幕只展示不触发，仅端点/尾冲刷后解析命令 | 绝不劫持外部软件快捷键；绝不凭未完结部分字幕误发消息 |
| 5. 双端状态漂移或语音发送丢弃手改文字 | 预览框改完字发出旧文本；失败发送被 10s 锁死无法重试 | 编辑框 150ms 防抖同步 Core；仅 `ok==true` 才写 10s 防重发锁；UI 按单调 `epoch` 丢弃乱序旧包；Core 崩溃 UI 自动拉起 | 严禁静默丢弃用户编辑；失败必可立即重试 |

---

## 二、模块边界与职责拆分

- **WPF 层（`src-ui`）**：仅作极薄视图壳与系统桥（毛玻璃卡片渲染、WeType 键鼠/HKL/窗口探针、系统托盘、设置窗、IPC 客户端）；不包含状态机推理或音频逻辑。
- **Rust Core 层（`src-rust`）**：唯一状态真相源，独占 WASAPI/重采样/AGC/VAD/KWS/DTW/StreamingASR/FallbackSenseVoice、确定性状态机、Orca CLI 超时并发调度、意图路由与非阻塞 IPC 服务端。
- **单文件卫生**：Rust 与 C# 模块按职责拆分（`audio_pipeline.rs`、`command_parser.rs`、`state_machine*.rs`、`orca_cli.rs`、`orca_open.rs`、`BubblePanels.cs`、`BubbleNeedsYouView.cs`、`BubbleWindowWeType.cs` 等），单文件保持清晰聚焦（≤1200 行）。

---

## 三、冻结状态机、看门狗超时与三态协议

### 1. 合法状态与硬看门狗
- `Standby`（无超时，60s 空闲卸载 `llama-server` 与 `SenseVoiceSmall`）
- `Enrolling`（60s 超时自动回 `Standby` 并显式推送快照同步 UI）
- `CommandPalette`（60s 无有效活动自动回 `Standby`；迁移时清空 `pending_palette_listen`）
- `LoadingNeedsYou`（**8s 硬超时**，超时返回已收到的在线结果 + 失败主机名单）
- `ReviewingNeedsYou`（180s 无活动安全回 `Standby`；按 `(env, number, event_id)` 去重渲染不重置滚动条；支持完整展示 `decisions[0..N]` 多决策与 `multi` 标识）
- `Listening` / `ListeningNeedsYouCustom`（400ms 切态保护窗 + **12s 等待开口** + **1.8s 说完停顿松键** + **45s 硬上限** + **`wetype_release_requested` 后独立 3.0s 等待 `WetypeFinal` 硬恢复超时**；兜底本机 ASR 转写独立 15s 看门狗）
- `Processing`（**25s 硬超时**，超时安全降级至 `ChoosingBot`）
- `ChoosingBot`（90s 无活动回 `Standby`）
- `PreviewConfirm` / `ConfirmingNeedsYouReply`（120s 无活动回 `Standby`；编辑框 150ms 防抖同步 Core）
- `Sending`（**12s 硬超时**，保留可点击的「取消」逃生出口）
- `OpeningBot`（**7s 硬超时**，详见 `V61_OPEN_BOT_CONTRACT.md`）
- `Toast`（1.8–2.5s 自动回 `Standby`）

### 2. 三态协议（`Succeeded / Skipped / Failed`）
- **收音通道三态**：`WeTypeActive`（探针确认 `wetype.flutter.setting` 可见）/ `FallbackLocalAsr`（WeType 未拉起，本机 `SenseVoiceSmall` 接管并显式黄标提示）/ `Failed`（双通道均不可用，明确报红原因并可点重说或关闭）。
- **发送通道三态**：`Delivered`（校验 CLI 返回 JSON `ok == true`，此时才写入 10s 防重发锁与 120s `recently_replied`）/ `SkippedDedup`（10s 内防重发跳过并明确提示）/ `Failed`（不写防重发锁，立即允许重试并透传真实错误）。
- **热键注册三态**：`Registered` / `DisabledByUser` / `ConflictFailed(err)`（失败在设置窗明确报红）。

---

## 四、4 条核心系统不变量

1. **不变量 I-1（音频与唤醒保真）**：`SmoothHoldAgc` 严格读取 `settings.json` 中的 `agc_max_gain`（默认 `12.0` + 峰值限幅）；Silero VAD 使用独立低增益（≤6x）流防粘连；DTW 使用 `dur_max = (max_dur_sec * 1.85).clamp(1.6, 2.6)` 与 `calibrated_speech_floor = (median_raw_rms * 0.06).clamp(0.00025, 0.0010)` 并记录 `dtw_reject_reason`；`kws_wake` 仅在静音 ≥1.2s 后重置。
2. **不变量 I-2（命令字幕同路径零抢跑）**：命令态统一走 256ms 环形预卷 + 640ms 尾静音冲刷（生产与测试共用唯一 `process_audio_frame`）；流式部分字幕仅展示，命令路由只在端点/尾冲刷完成后触发并按当前状态白名单过滤。
3. **不变量 I-3（零系统抢键 & 100% 收音不交白卷）**：彻底移除全局 `RegisterHotKey(VK_ESCAPE)`（仅焦点在己方输入框内用窗口 `PreviewKeyDown` 响应 Esc）；非输入态浮窗保持 `WS_EX_NOACTIVATE` 且按前台窗所在显示器定位；WeType 按键包含真实硬件 `wScan` + 切中文 HKL `0x08040804` + 探活 `wetype.flutter.setting` + 未弹起自动降级本机 `SenseVoiceSmall`（`%LOCALAPPDATA%\OrcaVoice\models\sensevoice-small\model.int8.onnx`）。
4. **不变量 I-4（全超时、非阻塞与配置守恒）**：`run_orca` 必带子进程超时与强杀（list/show 5s、send 10s）；IPC 每客户端独立有界发送线程（满则优先丢弃高频 `levels` 帧，绝不丢弃控制事件或阻塞音频线程）+ 协议版本握手 + Core 崩溃 UI 自动拉起；`settings.json` 支持平滑版本迁移，高危名单统一由 `settings.json` 驱动。

---

## 五、常驻服务可靠性设计

1. **幂等去重键**：发送去重键 `(target_env, bot_name, normalized_text)` 仅在 `Delivered(ok==true)` 后写 10s 锁；Needs-You 批复本地缓存 `(env, item_number, event_id)` 120s 防重复弹出。
2. **断连重连与崩溃恢复**：`IpcClient` 断连超 3 次检测核心进程存活，崩溃则退避拉起 `orcavoice-core.exe` 并握手 `protocol_version = 6`；Core 侧在 `wetype_release_requested` 后设 3.0s 租约，UI 失联自动回安全态。
3. **有限重试与指数退避**：WeType 拉起失败最多重试 1 次（间隔 150ms）即自动切本机 ASR；IPC 重连指数退避（200ms → 500ms → 1s → 2s，封顶 5s）；Core 自拉起限频防重启风暴。
4. **按需惰性卸载**：`SenseVoiceSmall` 与 `llama-server` 空闲 60s 自动卸载释放内存（待命 0 MB），待命 CPU 占用 < 1%。
5. **结构化可观测日志**：滚动日志按日分片保存在 `%LOCALAPPDATA%\OrcaVoice\logs\`（`core-YYYYMMDD.jsonl`、`ui-YYYYMMDD.log`），保留近 7 天。
