# 「小冰小冰（OrcaVoice v6.2.0）」唤醒升级、防误发根治与连续对话契约

本契约在 `V6_DETERMINISTIC_CONTRACT.md`、`V61_OPEN_BOT_CONTRACT.md` 与 `V611_INPLACE_SWITCH_AND_SCROLL_CONTRACT.md` 基础上冻结 v6.2.0 四大核心交付、状态转移表、系统不变量与 `CE-V62-1..5` 边界反例清单。

---

## 一、核心工程问题与确定性方案

| 编号 | 目标 / 根因 | 确定性方案 | 不可破边界（不变量） |
|---|---|---|---|
| **P0-1** | 收音写正文（`Listening` / `ListeningNeedsYouCustom`）句中被 `kws_fast_finish` / `kws_fast_needs_you` 误杀抢断 | 彻底移除 `Listening` 态全部句中抢跑动作（`FastFinishWetype` / `CheckNeedsYou` / `EnterChoosingBot` / `LockedBotStartListening`）；收音仅按自然 Silero VAD 停顿松键，仅保留显式 4 字紧急逃生词：`取消操作`、`关闭窗口`、`退出小冰`、`退出小卡` | **I-V62-1**：`Listening` / `ListeningNeedsYouCustom` 态下任何非 4 字逃生词（含 `说完了 / 发出去 / 确认发送 / 查看待处理 / 切换机器人 / 取消 / 关闭 / 第一个`）必须返回 `ListeningFastAction::None`，0 句中抢断 |
| **P0-2** | 预览卡未确认自动误发（2 字「发送」或个人 DTW 模糊命中或入态尾音串入） | 1. 从个人 DTW 校准与匹配中彻底移除 `send`（仅保留 11 个可逆导航口令；兼容加载旧 `cmd_profiles.json` 时静默忽略 `send` 且 100% 保留其余 11 项，不删不改旧文件）；<br>2. 全机器人统一要求完整 4 字 **「确认发送」**（`PreviewConfirm` 与 `ConfirmingNeedsYouReply` 均拒绝裸 2 字「发送 / 发出去 / 发吧」）；<br>3. 语音发送必须经 `tail_flushed` 核验完整「确认发送」且 `!has_negation_or_edit_intent`，**严禁空 ASR 触发发送，严禁任何 DTW 触发发送**；<br>4. 进入 `PreviewConfirm` / `ConfirmingNeedsYouReply` 武装 **800ms 入态防串音冷却窗**（丢弃前 800ms 残留尾音并重置流式解码器）；<br>5. 预览卡发送按钮与提示文案统一为「确认发送」（点击按钮依然即时生效） | **I-V62-2**：空 ASR 0 误发；裸 2 字「发送 / 发出去」0 误发；任意否定/修改句（`不要确认发送 / 先别确认发送 / 确认一下 / 确认发送之前`）0 误发；DTW 0 触发发送；入态前 800ms 语音帧 0 触发确认动作 |
| **F1** | 唤醒词升级「小冰小冰」+ 单字「上/下」高优势 DTW 放行 + 个人词表外挂 | 1. `config/keywords.txt` 与 `config/keywords_wake.example.txt` 升级为 4 字叠词「小冰小冰」（3 条声调变体，`:1.5 #0.25 @小冰小冰`）；<br>2. 启动加载 `enrollment\profile.json` 时若 `wake_word != cfg.wake_word`（如旧「小卡同学」模板），优雅降级为 `wake_enrolled = false`（KWS「小冰小冰」开箱即用，绝不删旧文件、绝不碰 `enrollment\commands\`）；<br>3. `cmd_enrollment.rs` 保留单字基础阈值 `0.40`，新增大优势放行规则：`best_cmd ∈ {往上滚, 往下滚}` 且 `best_dist <= 0.58` 且存在次优候选 `(second_dist - best_dist) >= 0.12` 时放行；<br>4. 启动加载 `keywords_cmd.txt` 时，若 `%LOCALAPPDATA%\OrcaVoice\keywords_custom.txt` 或 `%ORCAVOICE_HOME%\keywords_custom.txt` 存在，自动校验 token 合法性并安全合并有效行至运行时词表 | **I-V62-3**：旧「小卡同学」声纹模板 0 阻断「小冰小冰」唤醒且 0 文件破坏；<br>**I-V62-4**：单字高优势放行仅限 `往上滚 / 往下滚`，`0.57 vs 0.77`（间距 0.20）放行，`0.57 vs 0.62`（间距 0.05）严格拒绝；<br>**I-V62-5**：个人词表外挂留在用户本机不入开源仓，非法 token 行自动跳过不导致启动崩溃 |
| **F2** | 车机级「连续对话（免重复唤醒）」 | 1. `settings.json` 新增 `continuous_listen_sec`（默认 `30`，可选 `0 \| 10 \| 15 \| 30`，旧配置缺省自动默认 `30`），设置窗「声音校准」页提供档位选择；<br>2. **阅读小条发完自动回归**：从 `ReadingOrcaChat` 点/说「说话 / 回复」→ `Listening` → `PreviewConfirm` → `Sending` → `Toast(2s)` 结束后自动回归该机器人的 `ReadingOrcaChat`（35s 空闲收起、`WS_EX_NOACTIVATE`、绝不自动拉 WeType）；<br>3. **主面板 / 待处理发完保持连续待命窗**：非阅读小条入口发送成功（或批完最后一条待处理）后，若 `continuous_listen_sec > 0`，`Toast(2s)` 结束后自动进入 `CommandPalette` 连续待命态（`WS_EX_NOACTIVATE` 零抢焦点、绝不自动拉 WeType，底部柔和显示「连续对话中（Xs 无操作自动休眠）· 直接说命令或『关闭』」），有效操作重置计时，超时静默回 `Standby`，说「关闭」秒退 `Standby`；若 `continuous_listen_sec == 0`，`Toast` 结束立即回 `Standby` | **I-V62-6**：`ReadingOrcaChat` 回归与 `CommandPalette` 连续待命均严格保持 `WS_EX_NOACTIVATE`（0 抢焦点）且 `wetype_active == false`（0 自动拉 WeType）；<br>**I-V62-7**：`continuous_listen_sec == 0` 时非阅读入口 `Toast` 结束 100% 立即回 `Standby`；任何 `Toast` 期间说「关闭」立即清零后续连续动作回 `Standby` |

---

## 二、v6.2.0 核心状态转移表

| 当前状态 | 触发事件 / 条件 | 下一状态 | 音频管线 / UI 约束 |
|---|---|---|---|
| `Standby` | KWS `@小冰小冰` 或新模板 DTW 命中 | `CommandPalette` (`continuous_mode=false`, 60s) | 250ms 入态防串音窗；`WS_EX_NOACTIVATE` |
| `Listening` / `ListeningNeedsYouCustom` | KWS 命中 `取消操作 / 关闭窗口 / 退出小冰 / 退出小卡` | `Standby` | 立即释放 WeType / 清空 fallback 缓冲 |
| `Listening` / `ListeningNeedsYouCustom` | KWS 命中其他任意词（含 `说完了 / 发出去 / 查看待处理`） | 保持原态（无动作） | 绝不松键、绝不抢断；仅等自然 Silero VAD 静音松键 |
| `Listening` → `WetypeFinal` | 锁定目标收到非空正文 | `PreviewConfirm` | **800ms 入态防串音冷却窗**；禁用裸「发送」与 DTW 发送 |
| `PreviewConfirm` / `ConfirmingNeedsYouReply` | 语音 `tail_flushed` 核验完整「确认发送」且非空 ASR 且无否定词；或用户点击「确认发送」按钮 | `Sending` | 任何裸 2 字「发送」、空 ASR、DTW、否定句均严格拦在当前态 |
| `Sending` → `SendFinished(ok=true)`（来源 `ReadingOrcaChat`） | 发送成功 | `Toast(2s)` (`post_toast=ReturnReading(bot)`) | 绿标「已发送」2s；可说「关闭」立即退出 |
| `Toast(2s)`（`post_toast=ReturnReading(bot)`） | 2s 到期 | `ReadingOrcaChat(bot)` (35s 空闲) | 250ms 卡片护栏；`WS_EX_NOACTIVATE`；不拉 WeType |
| `Sending` → `SendFinished(ok=true)`（非阅读入口，或最后一条 Needs-You） | 发送成功且 `continuous_listen_sec > 0` | `Toast(2s)` (`post_toast=ContinuousPalette`) | 绿标「已发送」2s |
| `Sending` → `SendFinished(ok=true)`（非阅读入口） | 发送成功且 `continuous_listen_sec == 0` | `Toast(2s)` (`post_toast=Standby`) | 2s 后立即回 `Standby` |
| `Toast(2s)`（`post_toast=ContinuousPalette`） | 2s 到期 | `CommandPalette` (`continuous_mode=true`, `continuous_listen_sec`s) | 250ms 卡片护栏；`WS_EX_NOACTIVATE`；不拉 WeType；底部显示连续对话提示 |
| `CommandPalette` (`continuous_mode=true`) | `continuous_listen_sec` 秒无活动 / 说「关闭」 | `Standby` | 静默休眠，恢复待命 |

---

## 三、边界反例与红绿单测清单（`CE-V62-1..5`）

1. **`CE-V62-1`（Listening 零句中抢断）**：
   - 验证 `Listening` 与 `ListeningNeedsYouCustom` 对 `说完了 / 发出去 / 确认发送 / 查看待处理 / 切换机器人 / 第一个 / 取消 / 关闭 / 退出 / 算了 / 取消发送` 均返回 `is_command_allowed_in_state == false` 且 `on_kws_listening_command == ListeningFastAction::None`；
   - 验证 4 字紧急逃生词 `取消操作 / 关闭窗口 / 退出小冰 / 退出小卡` 返回 `ListeningFastAction::CancelStandby` 并清理至 `Standby`。
2. **`CE-V62-2`（PreviewConfirm / ConfirmingNeedsYouReply 800ms 护栏 + 全机器人统一「确认发送」）**：
   - 验证 `PreviewConfirm` / `ConfirmingNeedsYouReply` 武装 800ms 冷却窗（`CONFIRM_ENTRY_GUARD_MS == 800`）期间丢弃音频；
   - 验证普通机器人与高危机器人均拒绝裸「发送 / 发出去 / 发吧 / 确认 / 确认一下」，拒绝空 ASR + `@确认发送`，拒绝否定/修改句（`不要确认发送 / 先别确认发送 / 确认发送之前`），拒绝个人 DTW 触发发送；
   - 验证完整「确认发送」在 `tail_flushed` 核验通过后正常派发 `SendBot` / `SendNeedsYou`。
3. **`CE-V62-3`（旧唤醒模板优雅降级 + 旧 `cmd_profiles.json` 含 `send` 平滑兼容 + 个人词表外挂合并）**：
   - 验证 `profile.json` 含旧 `wake_word = "小卡同学"` 时 `EnrollmentProfile::load_for_wake_word(..., "小冰小冰")` 返回 `None`（不阻断 KWS「小冰小冰」），且磁盘旧 `profile.json` 未被删除、`enrollment/commands/` 完好无损；
   - 验证旧 `cmd_profiles.json` 含历史 `send` 项时能无损加载、`enrolled_count()` 仅统计 11 项导航口令、`match_utterance` 绝不返回 `发送` 且其余导航口令（如 `ord1` / `scroll_up` / `close`）100% 正常工作；
   - 验证 `keywords_custom.txt` 合法行自动合并、注释/空行/非法 token 行安全跳过不崩启动。
4. **`CE-V62-4`（单字「上/下」高优势 DTW 放行边界）**：
   - 验证基础阈值 `0.40` 保留；
   - 验证 `best_cmd = 往上滚 / 往下滚` 时：`0.57 vs 0.77`（间距 `0.20 >= 0.12`）放行，`0.57 vs 0.62`（间距 `0.05 < 0.12`）拒绝，`0.59 vs 0.85`（超 `0.58`）拒绝，非单字翻页命令（如 `第一个`）`0.57 vs 0.77` 拒绝，单候选无次优对照 `0.57 vs None` 拒绝。
5. **`CE-V62-5`（连续对话状态机全路径）**：
   - 验证 `ReadingOrcaChat(bot) -> 回复 -> Listening -> WetypeFinal -> PreviewConfirm -> 确认发送 -> Sending -> SendFinished(ok) -> Toast(2s) -> ReadingOrcaChat(bot)`（`wetype_active == false`）；
   - 验证 `CommandPalette -> 选机器人 -> Listening -> WetypeFinal -> PreviewConfirm -> 确认发送 -> Sending -> SendFinished(ok) -> Toast(2s) -> CommandPalette(continuous_mode=true, 30s)`，29s 仍保持、31s 静默回 `Standby`，且中途「关闭」秒退 `Standby`；
   - 验证 `continuous_listen_sec = 0` 时 `Toast(2s)` 结束立即回 `Standby`；
   - 验证旧 `settings.json` 缺省 `continuous_listen_sec` 自动默认 `30` 且旧 `wake_word = "小卡同学"` 平滑迁移至 `"小冰小冰"`。

---

## 四、便携热更新包与隐私卫生契约

- `scripts/package-portable-update.ps1` 产出便携热更包包含：`orcavoice-core.exe`、`OrcaVoice.exe`、`keywords.txt`（小冰小冰）、`keywords_cmd.txt`、`apply-portable-update.ps1`、`SHA256SUMS.txt`；
- `scripts/apply-portable-update.ps1` 严格先全量 SHA-256 验签、备份旧二进制、再覆盖更新，**100% 保留 `settings.json`、`enrollment\`、`keywords_custom.txt`、`api_key.dpapi` 与图标**（以 `-Encoding UTF8` 读取现有 `keywords_wake.txt`，仅当缺失、仍为旧版非 `@小冰小冰` 词表或显式 `-UpdateKeywords` 时备份并升级唤醒词表；老机器如需同步将新逃生词 `@退出小冰` 写入基础 `keywords_cmd.txt` 可加 `-UpdateKeywords`，不加时 Rust 状态白名单仍严格封堵旧词表中的 `@说完了/@发送`）；
- 全仓所有 `.rs`/`.cs` 源文件物理行数严格 `<= 1200` 行；全仓严禁私密机器人名、公司名、真实 UUID、本地绝对路径与禁止二进制文件。
