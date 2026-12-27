# 「小卡同学（OrcaVoice v6.1.1）」现有 Orca 主窗原地切页与免手整页滚动契约

本契约在 `V6_DETERMINISTIC_CONTRACT.md` 与 `V61_OPEN_BOT_CONTRACT.md` 基础上升级两项核心体验：
1. **现有 Orca 主窗原地切页（0 新建窗口）**：不再弹出独立或重复窗口，直接通过 `orca window focus main --json` + 原生 .NET `UIAutomationClient` 精确匹配主窗左侧栏机器人卡片并原地切换；
2. **免手语音整页翻页阅读小条（`ReadingOrcaChat`）**：右下角无焦点毛玻璃小条支持连续语音「往上滚 / 往下滚 / 切到+机器人名 / 回复 / 关闭」，通过原生 UIA `ScrollPattern` 精确整页翻页，零鼠标移动、光标在输入框内同样生效。

---

## 一、核心工程风险与确定性方案

| 风险场景 | 级联后果 | 确定性方案 | 不可破边界 |
|---|---|---|---|
| 1. 弹出独立新窗口 | 桌面堆叠重复机器人窗口 | 默认路径彻底禁用 `--new-window`；走 `orca window focus main --json` + 原生 UIA 左侧栏 `InvokePattern` 原地切换，切换前后核验 `window list` 窗口总数不变 | **0 新建窗口**；找不到主窗或目标机器人时诚实返回 `Failed(reason)`，绝不偷偷弹新窗 |
| 2. 侧栏子串匹配串台 | 短名（如 `助理`）误点长名（如 `主助理`） | UIA 仅在左侧栏区域（`X < rootRect.X + min(760, width * 0.42)`）以 `PropertyCondition(NameProperty, botName)` 做**精确等值匹配**；定位父 `ControlType.Group` 执行 `InvokePattern`（折叠时自动展开 `Bots` 分组） | 同前缀/包含关系的机器人名 100% 精确隔离 |
| 3. 模拟鼠标点击发翻页键 | 误点消息链接/按钮，或焦点卡在底部输入框内滚不动 | 优先调用聊天容器原生 UIA `ScrollPattern.Scroll(NoAmount, LargeDecrement/LargeIncrement)` 实现整页上下翻页，零鼠标移动、光标在输入框内照样生效；仅无原生滚动容器且确认焦点不在 `ControlType.Edit` 时降级硬件 `PageUp/PageDown` | 绝不误触聊天内链接；绝不向输入框误发翻页键 |
| 4. UIA 阻塞主线程或并发竞争 | 浮窗卡顿、快速连喊导致并发乱序 | `OrcaMainWindowBridge.cs` 全部 CLI/UIA 操作在后台线程经 `SemaphoreSlim(1,1)` 串行执行，总预算硬超时 `5000ms`；阅读小条保持 `WS_EX_NOACTIVATE` 无焦点 | UI 线程零阻塞；`ReadingOrcaChat` 态 0 抢焦点；35s 无操作自动收起 |
| 5. 否定词或语境词误触发翻页/回复 | 「别往下滚 / 不要回复 / 看看他的回复」误动作 | 翻页与 `ReadingOrcaChat` 下的 `@回复` KWS 均延后至 `tail_flushed` 与 `StreamingAsr` 联合仲裁，前置否定/长度/前缀护栏；同时支持「打开/切到 + 机器人/序号」混合仲裁并屏蔽裸序号/裸名误选 | 否定句 0 误滚、0 误开麦；全仓单文件严格 `≤ 1200` 行 |

---

## 二、状态机增量与跨进程三态协议

1. **新增状态 `VoiceState::ReadingOrcaChat`（`"reading_orca_chat"`）**：
   - 35 秒无操作自动收起回 `Standby`（每次有效滚屏或切机器人重置计时）；
   - 右下角极简无焦点毛玻璃小条（`WS_EX_NOACTIVATE`），展示 `正在看：<机器人名>`（或 `Orca 页面滚动`）+ 5 根微声波 + 实时字幕条 + 4 个纯文字胶囊（`上页` / `下页` / `说话` / `关闭`）；
   - 合法口令：
     - `往下滚 / 向下滚 / 往下翻 / 向下翻 / 下一页 / 下翻 / 翻页` → 原地向下翻一页；
     - `往上滚 / 向上滚 / 往上翻 / 向上翻 / 上一页 / 上翻` → 原地向上翻一页；
     - `打开/切到/查看/看看 + <动态机器人名/第一个~第六个>` → 原地切到新机器人并更新小条；
     - `回复 / 说话 / 发消息` → 已绑定 `reading_bot` 时直入 `Listening` 锁该机器人收音，未绑定时打开 `CommandPalette`；
     - `关闭 / 退出 / 取消 / 算了 / 关闭窗口` → 收起小条回 `Standby`（保留 Orca 主窗在前台）。
2. **`CommandPalette` 直接滚屏入口**：
   - 刚唤醒 `CommandPalette` 直接喊 `往下滚 / 往上滚 / 下一页 / 上一页` → 立刻聚焦 Orca 主窗滚动一页并进入 `ReadingOrcaChat` 支持继续免手连滚。
3. **Core ↔ UI 跨进程三态协议（总硬超时 5s）**：
   - Core → UI：`switch_orca_bot_inplace { epoch, bot_name, host_name }` / `scroll_orca_chat { epoch, direction }`
   - UI → Core：`orca_action_result { epoch, action, ok, status, bot_name, detail }`
   - 三态值：
     - 切换：`switched`（入 `ReadingOrcaChat`）/ `failed`（`Toast` 诚实报原因，绝不弹新窗）
     - 滚屏：`scrolled`（`已向上/向下翻页`）/ `at_boundary`（`已到顶部/已到底部`）/ `failed`（提示真实原因）

---

## 三、自动化单测覆盖（`cargo test`）

- `ce_v611_1_scroll_and_reading_commands_with_negation_guard`：验证 `CommandPalette` / `ReadingOrcaChat` 全部滚屏/回复/切换/关闭正负用例、否定词拒判与 `ReadingOrcaChat` 完整状态机生命周期（含 35s 空闲看门狗）；
- `ce_v611_gate_a_r1_p1_reply_and_reading_hybrid_open_guards`：验证 `reading_orca_chat` 下延后 `@回复` 否定与语境句拒判、高优 ASR 口令覆盖、以及混合前缀打开仲裁与裸序数/裸机器人名屏蔽。

---

## 四、v6.1.2 极简滚屏、两步编号切页与 12 口令个人声学校准增量

1. **双阅读页极简「上 / 下」与「到底部 / 到顶部」**：
   - `ReadingOrcaChat`（6 胶囊小条：`上页 | 下页 | 到底 | 切机器人 | 说话 | 关闭`）与 `ReviewingNeedsYou`（Needs-You 富文本阅读卡）均支持极简单字「上 / 下」、两字「上页 / 下页 / 往上 / 往下 / 上滚 / 下滚」（含常见同音「网上滚」）以及一键跳转「到底部 / 滚到底部 / 回底部 / 到顶部 / 滚到顶部 / 回顶部」；
   - `CommandPalette` 严格禁止裸单字「上 / 下」，`ReviewingNeedsYou` 完整保留「上一个 / 下一个 / 上一条 / 下一条」用于待办队列切换，所有单字指令叠加 `peak_rms >= 0.0012` 环境底噪门限与否定词拒判；
   - `OrcaMainWindowBridge.ScrollChatPage` 扩展支持 `"up" | "down" | "top" | "bottom"`，优先经 UIA `ScrollPattern.SetScrollPercent(NoScroll, 0/100)` 一步到位，必要时降级硬件 `Ctrl+Home` / `Ctrl+End`（前置非输入框焦点校验）；`BubbleWindow.OnScrollNeedsYou` 支持 `80%` 视口整页滚屏、置顶/置底及实时字幕回执。
2. **两步编号原地切页（`VoiceState::ChoosingBotToOpen`）**：
   - 在 `CommandPalette` 或 `ReadingOrcaChat` 说 **「切换机器人 / 切机器人 / 换机器人 / 切换页面」**（或阅读小条说「换一个」、点击「切机器人」胶囊），进入 `ChoosingBotToOpen`（60s 无操作自动收起）；
   - 在 `ChoosingBotToOpen` 内说 **「第一个~第六个 / 一号~六号」** 或动态机器人名，直接触发原地 `OpeningBot` 切页，**绝不进入 `Listening` 或拉起 WeType**；
   - `@切换机器人 / @换机器人` KWS 延后至 `tail_flushed` 统一仲裁，严格拦截否定词、日常长句及 `CommandPalette` 下的「换一个」。
3. **12 高频口令个人 Log-Mel + DTW 声学校准（`cmd_enrollment.rs` + `SettingsCmdEnrollPanel.cs`）**：
   - 精选 12 项高频短口令（`第一个`~`第六个`、`上`、`下`、`到底部`、`切换机器人`、`发送`、`关闭`），独立存储于 `%LOCALAPPDATA%\OrcaVoice\enrollment\commands\`（每项最多保留 2 遍并轮换槽位 1↔2 零孤儿 WAV），**100% 隔离且绝不触碰唤醒词校准**；
   - 仅当通用 `StreamingAsr` + KWS 仲裁返回 `None` 或 `AmbiguousOrdinal` 时触发补救，严格受状态白名单、高危生产禁裸「发送」、否定词/打开前缀/多数字冲突/长句（`> 6` 字）/单字限长（`≤ 2` 字）、距离阈值与 `0.045` 次优间隔多重门禁保护；
   - `Enrolling` 看门狗追踪 `idle_age`（连续活跃说话期间绝不中断 12 项批量录入，60s 真正静音后自动退出并清理会话状态与 UI 胶囊高亮）。
4. **v6.1.2 新增自动化单测（`tests_v612.rs`，全仓共 25 项单测）**：
   - `ce_v612_1_minimal_scroll_and_top_bottom_with_needs_you_disambiguation`
   - `ce_v612_2_choosing_bot_to_open_two_step_never_launches_listening`
   - `ce_v612_3_personal_command_dtw_dual_gate_and_guards`
   - `ce_v612_gate_a_r1_p1_enrolling_idle_watchdog_allows_12_item_batch`
   - `ce_v612_gate_a_r1_p1_deferred_switch_kws_and_huanyige_guard`
   - `ce_v612_gate_a_r1_p2_dtw_depth_guards_and_wav_slot_rotation`

---

## 五、v6.1.3 个人 DTW 分档校准、阅读态防误退与跨机构建卫生

1. **孤立单字 `"不"` / `"别"` 不阻断个人 DTW 救回**：
   - `has_negation_or_edit_intent` 对长度 `<= 1` 的孤立单字强制返回 `false`，继续严格拦截所有 `>= 2` 字否定句（`不要 / 不上 / 不下 / 别翻 / 不要到底` 等），确保短口令被 ASR 误听为单字 `"不"` 时已录个人 DTW 模板仍可精准救回。
2. **12×12 个人声学模板动态分档阈值（`effective_threshold_for_slug`）**：
   - 序数 `ord1..ord6` 保持严格上限 `0.36` + `0.045` 次优间隔防串号；
   - 单字翻页 `scroll_up` / `scroll_down` 动态分档至 `0.40`；
   - 非序数控制词 `scroll_bottom` / `switch_bot` / `send` / `close` 动态分档至 `0.42`（兼容已落盘旧模板无需重录；高危生产确认态仍铁律禁止 DTW 短词「发送」绕过「确认发送」）。
3. **阅读态 `@算了 / @退出 / @取消` 延后防误退**：
   - 在 `reading_orca_chat` 与 `reviewing_needs_you` 态将 2 字退出 KWS 统一延后至 `pending_close_kws` 在 `tail_flushed` 阶段与 ASR 联合仲裁；其中 `@算了` 必须有 ASR 含 `算/关/退/取/消` 佐证才触发，根治无意语流误踢阅读小条。
4. **极简 `上 / 下 / 底部 / 顶部` 与跨机零 C 盘构建卫生**：
   - 在 `reading_orca_chat`、`reviewing_needs_you` 与 `command_palette` 统一支持极简 `上 / 下`（叠加 `peak_rms >= 0.0012` 防底噪）及 2 字 `底部 / 顶部`（`choosing_bot` / `choosing_bot_to_open` / `preview_confirm` 仍严格禁止裸 `上/下`）；
   - 清零 `audio.rs` 在 `rustc 1.97.1` 下 2 处 `clippy::needless_range_loop`；`build.ps1` 支持外置 `CARGO_TARGET_DIR`；`src-ui/build.ps1` 支持 `ORCAVOICE_UI_OUT` 且默认输出至 `$PSScriptRoot\..\OrcaVoice.exe`；`UiLogger.cs` 支持 `ORCAVOICE_HOME` 覆写日志根目录；
   - 新增单测 `ce_v613_isolated_bu_dtw_rescue_reading_suanle_guard_and_bottom_top`（全仓共 26 项单测）。
