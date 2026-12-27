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
