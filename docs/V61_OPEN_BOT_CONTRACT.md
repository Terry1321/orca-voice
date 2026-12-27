# 「小卡同学（OrcaVoice v6.1）」锁目标防劫持与免手打开机器人主聊天窗契约

本契约在 `V6_DETERMINISTIC_CONTRACT.md` 基础上新增 v6.1 两项核心能力：
1. **锁定目标零劫持**：在指令面板或选机器人界面锁定发送对象后，正文里即使提及任何其他机器人名字或包含「不是/不对」，也绝不触发模型重路由或删改正文；
2. **免手语音 / 按钮打开任意 Orca 机器人主聊天窗**：通过官方 `orca` CLI 动态解析本机及远端配对主机，优先复用已打开窗口（~97ms），未开则自动拉起新窗口并安全置顶。

---

## 一、核心风险与确定性设计

| 风险场景 | 级联后果 | 确定性方案 | 不可破边界 |
|---|---|---|---|
| 1. 锁定目标后正文提及他名或含「不对/不是」或使用云端模式 | 擅自退回 `Processing` 调模型改派目标并删改正文 | `on_wetype_final` 凡 `selected_bot.is_some()`，仅拦截纯短取消/重说口令与末尾发送尾词，**100% 跳过模型/改派逻辑，`<50ms` 原文直通 `PreviewConfirm`** | 仅用户显式点击或口喊「换机器人 / 切换机器人」可换目标；绝不删改正文机器人名 |
| 2. 对远端配对服务器机器人误传主机显示名或 `--environment` | `orca open` 报 `invalid_argument` / `selector_not_found`，打开失败 | 遵循官方协议：动态读 `orca environment list --json` 映射 `runtime:<env_id>`，先查 `orca window list --json` 复用已有窗（`window focus` ~97ms），未开则 `orca open --new-window --bot <name> --host <local\|runtime:id> --json` | 严禁硬编码主机 UUID；单次硬超时 6s 并主动 `kill()` |
| 3. `CommandPalette` 喊「打开开发助手」时 KWS 抢跑 `@开发助手` | 误当成选机器人拉起微信语音，无法打开窗口 | `CommandPalette` / `ChoosingBot` 中机器人名 KWS 命中统一延后至 `tail_flushed` 与 `StreamingAsr` 联合仲裁（ASR 优先），识别 `打开/查看/切到/看看 + 目标` 走 `OpenBotWindow` | 裸「第一个/开发助手」仍为选定发消息；裸「打开」无目标不误开任何窗 |
| 4. 打开机器人窗口成功后，浮窗收起触发 `RestorePreviousForeground` | 刚带到前台的 Orca 窗口被抢回旧软件 | Core 打开成功发 `focus_orca_window` 事件；UI 清除 `_prevForeground` 禁止回抢旧窗，若受 Windows 前景锁限制则轻度 `ShowWindow(SW_RESTORE)` + `SetForegroundWindow` | 不与 Orca 争抢焦点；重复打开已开窗复用既有 `windowKey` 不刷一堆重复窗 |
| 5. 语音「重说」残留兜底音频缓冲 | 极端兜底录音混入旧静音或前一句音频 | 所有进入 `Listening` 路径与语音「重说」统一调用 `pipeline.clear_fallback_buffer()` | 每次收音从干净缓冲启动 |

---

## 二、Orca CLI 窗口打开协议规范

### 2.1 主机与配对环境映射（`orca environment list --json`）
```json
{
  "ok": true,
  "result": {
    "environments": [
      { "id": "env-remote-server", "name": "Remote-Server", "hostPlatform": "linux" },
      { "id": "env-workstation-b", "name": "Workstation-B", "hostPlatform": "win32" }
    ]
  }
}
```
- 本机机器人（`server_on == None`）：`--host local`
- 远端配对主机机器人（`server_on == Some(env_name)`）：映射为 `--host runtime:<env.id>`（内置 60s TTL 缓存，未命中时自动刷新）。

### 2.2 协议调用顺序与校验样本
1. 先查 `orca window list --json`，若已存在匹配的 `live: true` 机器人窗口，执行 `orca window focus <windowKey> --json`（校验 `ok == true && result.focused == true`），返回状态 `focused_existing`；
2. 否则执行 `orca open --new-window --bot '<name>' --host '<local|runtime:env_id>' --json`（校验 `ok == true && result.ok == true`），返回状态 `opened`；
3. 上述流程共享 `6s` 总超时预算，超时或任意失败诚实返回 `status = "failed"` 与真实错误原因。

参考 JSON 响应结构：
```json
{
  "ok": true,
  "result": {
    "ok": true,
    "windowKey": "wk-example-001",
    "kind": "bot",
    "label": "开发助手",
    "claim": {
      "kind": "bot",
      "hostId": "runtime:env-workstation-b",
      "botId": "bot-dev-id"
    }
  }
}
```

---

## 三、新增系统不变量（v6.1）

1. **不变量 I-5（锁定目标零劫持）**：`selected_bot.is_some()` 进入 `Listening` 并提交 `on_wetype_final` 后，除纯短取消/重说口令外，任意正文均跳过模型路由、保留正文原样并 `<50ms` 直通 `PreviewConfirm(locked_bot)`。
2. **不变量 I-6（打开窗口三态协议与 6s 硬超时）**：新增状态 `VoiceState::OpeningBot`（独立 7s 看门狗保护，保留「取消」按钮）；`open_bot_window` 严格返回 `focused_existing` / `opened` / `failed` 三态。
3. **不变量 I-7（语音打开指令与选发消息严格零冲突）**：
   - `CommandPalette` 含动作前缀 `打开 / 查看 / 切到 / 切换到 / 看看 / 跳到 / 跳转到 / 进入` + 明确目标（任意动态发现的机器人名或唯一序号 `1..=6`）→ `OpenBotWindow`；
   - 裸序号（`第一个`~`第六个`、`一号`~`六号`）或裸机器人名 → 选定机器人发语音消息；
   - 裸 `打开`（无目标）、双目标冲突或含否定词（`不要打开 / 别打开`）→ 返回 `None`，绝不误开；
   - `PreviewConfirm` 与刚发完消息后的 `Toast` 支持点击或口喊「打开窗口」直达对应机器人主聊天窗。
4. **不变量 I-8（全仓模块卫生 & 缓冲清零）**：单文件严格 `≤ 1200` 行；所有进入 `Listening` 路径与语音「重说」路径均调用 `pipeline.clear_fallback_buffer()`。

---

## 四、自动化单测覆盖（`cargo test`）

- `ce_v61_1_locked_bot_never_hijacked_by_other_bot_mention_in_body`：验证锁定目标后 140+ 字提及他名正文 0 LLM 调用、`<50ms` 直通预览且不删改正文；
- `ce_v61_2_open_bot_window_intent_and_disambiguation`：验证动态机器人名与序号打开解析、裸选发消息区分、否定/冲突拒判、延后 KWS 联合仲裁；
- `ce_v61_3_open_bot_json_parsers_and_toast_open_window`：验证 `orca open` / `window focus` / `environment list` / `window list` 严格 JSON 校验与发完消息后 `Toast` 语音「打开窗口」；
- `gate_a_p0_1_session_epoch_never_desyncs_after_locked_retry_or_cancel`：验证锁定态「重说」/「取消」链后 `session_epoch` 严格同步；
- `gate_a_p1_1_and_p1_2_open_ordinal_homophones_and_step6_negation_conflicts`：验证同音序数打开救援与否定/双机器人冲突屏蔽。
