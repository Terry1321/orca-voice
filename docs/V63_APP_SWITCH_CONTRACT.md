# 「小冰小冰（OrcaVoice v6.3.0）」语音切换常用软件与白名单直达微信聊天窗契约

本契约在 v6.0 ~ v6.2 各契约基础上冻结 v6.3.0 的两项交付、状态转移、不变量与 `CE-V63-1..6` 反例清单。先有本契约，后有代码。

---

## 一、功能 1：语音切换常用软件

### 1. 内置目标

| id | 显示名 | 名词别名 | 进程（按优先级） |
|---|---|---|---|
| `wechat` | 微信 | 微信 | `WeChat` / `Weixin` |
| `browser` | 浏览器 | 浏览器、Chrome、谷歌浏览器 | `chrome` → `msedge` |
| `orca` | 欧卡 | 欧卡、Orca | 复用 `OrcaMainWindowBridge.FindOrcaMainHwnd` |
| `wps` | WPS | 文档、WPS | `wps` → `et` → `wpp` |
| `desktop` | 桌面 | 桌面 | `Shell.Application.MinimizeAll`（幂等；不用会把窗口又弹回来的 `ToggleDesktop`） |

- 句式（去标点、忽略大小写后**整句精确匹配**）：`[帮我|请|请帮我|给我|我要|我想] + (打开|切换到|切到|切回|切) + 名词 + [吧|啊|呀]`；桌面为 `回到桌面 / 切桌面 / 切到桌面 / 切换到桌面 / 切回桌面 / 显示桌面`。
- `app_targets.json`（`%LOCALAPPDATA%\OrcaVoice\`，其次 `ORCAVOICE_HOME\`）可新增目标，或按相同 `id` 用所提供的字段替换内置字段。文件缺失或损坏时安全退回内置 5 项。
- 只由 Rust 核心读取配置并经 IPC 下发进程/窗口匹配信息，UI 不另读一份配置（单一事实源）。

### 2. 触发边界

- 仅 `CommandPalette / ReadingOrcaChat / ChoosingBotToOpen`，其余状态一律拒绝。
- 只在 `tail_flushed` 后用完整句仲裁；`norm_len <= 8`；含否定/修改意图或问号即拒绝。
- KWS 命中（`@打开微信` 等）只作为**佐证**：空 ASR 不触发；仅当完整句是同一目标的已知近音误识（弱别名 / 弱动词，如「接浏览器」「打开鸥卡」）时才补救，否则丢弃。实测 KWS 在「不要打开微信」里同样会命中，所以完整句始终有否决权。
- 若 `orca bot list` 中恰有机器人与该名词同名，保持 v6.1 行为：打开机器人优先。

### 3. 执行与回报

- 主路径为纯 Win32（枚举窗口 + 还原 + 置顶），零模拟按键。
- 微信最小化或藏在托盘时，仅对**进程已核对为微信**、且类名/标题符合主窗的隐藏窗口尝试还原。
- 置顶后回读 `GetForegroundWindow` 核验；未打开、被系统前台锁拦截、超时都如实报失败，不显示绿标。
- `SemaphoreSlim(1,1)` 串行，5000ms 总硬超时，全程后台线程。

---

## 二、功能 2：白名单直达微信聊天窗

### 1. 白名单来源（仅本机，不入仓）

1. `%LOCALAPPDATA%\OrcaVoice\wechat_contacts.json`，其次 `ORCAVOICE_HOME\wechat_contacts.json`；
2. 以上都**不存在**时，只读兼容 `%LOCALAPPDATA%\DailyActivity\contacts-rules.json` 的 `contacts`（键为精确备注名，`alias` 为称呼）与 `work_groups`（精确群名）；
3. 文件缺失或损坏 → 空表。已存在但损坏的 `wechat_contacts.json` 不会悄悄退回第 2 项。

别名按中/英文括号、斜杠、顿号、逗号、分号、竖线拆成独立称呼（`三哥（张小三）` → `三哥`、`张小三`）；归一化后不足 2 个字的称呼丢弃。含控制字符或超过 64 字的备注名丢弃。

### 2. 文法

- `打开微信找X / 切微信找X / 切到微信找X / 微信找X / 打开和X的聊天 / 切到和X的聊天`，仅 `CommandPalette / ReadingOrcaChat`，`norm_len <= 18`，无否定。
- X 与备注名/别名**精确相等**（去标点、忽略大小写）才算命中。未命中或对应多个不同备注名 → 拒绝，提示「未在微信常用联系人白名单中找到，已取消」，不搜索。
- 一旦句子属于「微信找」文法，绝不回落成选中机器人。`打开和X的聊天` 未命中白名单而 X 是机器人时，保持 v6.1 打开机器人。

### 3. 零自动发送（硬不变量）

执行序列固定为：置顶微信主窗 → 备份剪贴板 → `Ctrl+F` → 写入白名单备注名 → `Ctrl+V` → 等 400ms → **恰好 1 次 `Enter`** → 返回。

**I-V63-1 搜索框焦点闸门（比原始需求更严）**：如果 `Ctrl+F` 没有把焦点送进搜索框，后续的粘贴加 `Enter` 会把名字（连同已有草稿）当作消息发给当前聊天对象。因此在粘贴前与 `Enter` 前各核验一次：前台必须是微信主窗，并且系统光标或 UIA 焦点编辑框位于主窗左上搜索区。**无法证明就停止**，提示「未能确认微信搜索框，为防误发已停止」。

其余不变量：
- **I-V63-2**：`WeChatContactBridge.cs` 只有 1 处 `Enter` 调用，无正文参数、无点击、无发送逻辑（由单测静态审计源码）。
- **I-V63-3**：每次按键前核验未取消、未超时、前台未变、用户没有按住修饰键。
- **I-V63-4**：剪贴板恢复在 `finally`；保留文本、富文本、文件列表与图片；若现有内容无法备份则一个键都不按。操作期间用户自己复制了新内容（序列号变化）时不覆盖。
- **I-V63-5**：与软件切换共用同一把串行闸门，不会互相抢窗口。
- **I-V63-6**：无法读到微信当前会话名，因此提示文案写「请核对聊天窗」，不宣称已核实。
- **I-V63-7**：日志与命令标识只用白名单序号，不写联系人姓名（实时字幕日志沿用既有行为）。

---

## 三、状态转移

| 当前状态 | 事件 | 下一状态 | 约束 |
|---|---|---|---|
| `CommandPalette / ReadingOrcaChat / ChoosingBotToOpen` | 软件口令 | `SwitchingApp` | 清 `reading_bot / selected_bot / return_to_reading_bot`；UI 清 `_prevForeground` |
| `CommandPalette / ReadingOrcaChat` | 白名单找人 | `SwitchingApp` | 同上 |
| `CommandPalette / ReadingOrcaChat` | 未命中或歧义 | 不变 | 琥珀提示 |
| `SwitchingApp` | 结果成功（epoch 一致） | `Toast(1.5s)` 绿标 | 到期：`continuous_listen_sec > 0` → 连续待命；`= 0` → `Standby` |
| `SwitchingApp` | 结果失败 | `Toast(2.8s)` 琥珀 | 到期回 `Standby`（与既有失败 Toast 一致） |
| `SwitchingApp` | 6s 无结果 | `Toast` 琥珀 | 迟到结果按状态/epoch 丢弃；UI 侧停止后续按键 |
| `SwitchingApp` | 用户关闭 | `Standby` | 同上 |

---

## 四、反例与单测（`CE-V63-1..6`）

1. 五类切换正例在三个允许状态全部命中；在 `Listening / PreviewConfirm / ReviewingNeedsYou` 等全部拒绝。
2. 否定、疑问、长句（`不要打开微信 / 别切浏览器 / 不用回桌面 / 微信发给我的文件在哪 / 浏览器打不开了 / 打开微信文件`）全部拒绝；KWS 命中加空 ASR 或不符 ASR 也拒绝。
3. 白名单解析：两种格式、别名拆分、歧义、缺失、损坏、控制字符。
4. 找人文法正反例，含「不回落成机器人」。
5. 切换 → Toast → 连续待命 / `Standby`，不泄漏 `return_to_reading_bot`；失败、超时、迟到结果。
6. `WeChatContactBridge.cs` 源码静态审计，与 `app_targets.json` 扩展/覆盖。
