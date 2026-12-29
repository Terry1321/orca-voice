# OrcaVoice（小冰小冰）

> [!CAUTION]
> **许可协议与免责声明（使用前必读） / License & Disclaimer**
> - **免费开源（Source-Available）**，**严禁任何商业用途**（禁止出售、商业集成、SaaS 托管、商业分发或任何直接/间接营利使用）。
> - **仅限个人自用与本机测试**，**禁止用于任何其他用途**（严禁未经授权监听、录音或识别他人语音与隐私信息，严禁任何违法违规行为）。
> - **按「现状」（AS-IS）提供，作者不承担任何法律责任**：作者不对任何使用、误用、二次修改或由此产生的任何直接、间接或法律后果承担任何责任，全部风险与合规责任由使用者自行承担。完整条款见 [LICENSE](./LICENSE)。
>
> *English summary: Free & source-available strictly for **non-commercial personal self-use and local testing only**. No other uses permitted. Provided **AS-IS** with no warranty and **zero legal liability** assumed by the author. See [LICENSE](./LICENSE).*

---

## 简介 / Overview

**OrcaVoice（小冰小冰 v7.1.0）** 是一款面向 Windows 10/11 的**纯本地语音唤醒与 Orca 多机器人免手调度桌面助手**（Rust 高性能音频/状态机核心 + C# WPF 无焦点毛玻璃浮窗）。

在电脑上安装 Orca 后，无需切窗口、无需动手，喊一声 **「小冰小冰」** 即可自动发现本机及已配对远端主机上的全部 Orca 机器人，实现**车机级连续对话（免重复唤醒）、零句中抢断收音、全机器人统一「确认发送」防误发、两步编号原地主窗零新建窗口切页、双阅读页极简「上 / 下 / 到底部」高优势 DTW 免手翻页与全端待处理（Needs-You）富文本语音审批**。

---

## 核心特性 / Key Features

- **旁边有人说话、孩子在哭时更稳（v7.1.0）**：
  - 旁人说话盖住「不」时，「不确认发送」可能被听成「确认发送」。现在发送前会核对声音里有没有文字解释不了的人声，再放慢读一遍；对不上就不发送；
  - 哭声、关门声、碰到麦克风也可能盖住「停」「不要」。句子前后或中间有响声时不发送，提示「有噪声」。**旁边有人说话、孩子在哭，或空调、风扇、电视声音较大时，请直接点按钮发送**；
  - 这项检查不是万无一失：响声正好盖住句尾的「吗」或句首的「不」时，仍可能误发；说得快时更容易，正常语速也可能。说完「确认发送」超过约半秒才说「停」，也可能来不及。不想发时请点按钮取消，不要只靠说话；
  - 语音发送请只说 **「确认发送」** 或 **「确定发送」**（「好的，确认发送」也可以）。前面只带一个字，如「嗯，确认发送」「请确认发送」，会请你重说，因为被盖住的「停」听起来就是这样；
  - 设置 → 识别里新增三项，**都默认关闭**，缺少模型时自动等同没有打开：「听不懂时降噪再听一次」「旁边有人说话时，只听主人」（需要先录主人声音）「试验：尽量只认主人的声音说『确认发送』」；
  - 补救听到的内容只用于翻页、切换软件、返回主页和看待处理，不会关闭、点击、选编号、输入或发送；
  - 声纹只能减少误触，**不是防冒充的安全锁**：可疑时会请你再说一次，明显不像主人就不发送，点按钮始终可用；
  - 主人声音只存在这台电脑（Windows 账户加密），可一键删除。可选模型用 `fetch-models.ps1` 下载并核对 SHA-256；
  - 微信 4.x 置顶会话很多时，找人不再因超时停在半路，超时后会清掉搜索框里的字。
- **听得更全、转交有回音（v7.0.1）**：
  - 新卡片刚出现就开口，翻页、选择等口令的句首不再被截掉；确认发送的卡片上说早了会整句作废，并提示再说一次；
  - 远处的微弱杂音不再被当成「别」而挡住下一句；常见的少字、同音说法和多出来的「？」不影响翻页、选编号和切换；
  - 待处理批复后先隐藏 30 分钟，对方处理后提示已签收，超时未处理会重新出现并注明；
  - 设置里新增 **「测试识别」**，用内置测试音检查云端识别的地址、模型和 API Key；
  - **普通话、粤语都能说**：「向下碌 / 返主页 / 睇下有咩需要我 / 开微信 / 关咗第三个」，不用另下模型；「唔好 / 咪 / 唔使」与「不要」一样会拦下发送；
  - 看微信、浏览器、Orca 或待处理时，直接说 **「有什么需要我的 / 返回主页 / 打开微信」** 就能过去；听写和确认发送时不会跳走；
  - 确认发送前说 **「继续说」** 接着加内容，原文保留；**「确定发送」** 与「确认发送」同样有效；
  - 微信会话、浏览器标签和 WPS 文档自动标号：**「第三个 / 关闭第三个 / 恢复标签」**，只剩一个标签时不会关；网页里的内容说 **「网页标号」**；
  - **「全屏 / 还原窗口」**，WPS 里 **「下一个文档 / 下一个表 / 关闭当前文档」**；
  - 设置里可打开 **真声评测录音**（默认关）：短口令只存本机，24 小时自动删除，用来比较识别效果。
- **四层新架构、整句识别与屏幕编号（v7.0.0）**：
  - 唤醒后的口令改由本机 `SenseVoiceSmall` 整句识别，替换旧的 14M 流式小模型和口令词表；设置里可选云端识别优先，断网或 2.5 秒没有结果时自动用本机；
  - Rust 核心分为收音、识别、总控、插件四层：总控只认识工具表，微信、浏览器、Orca 都是插件，每个动作先过 L0 / L1 / L2 安全闸门（设计参考微软 UFO²，见 `docs/V70_RUST_ARCHITECTURE_BLUEPRINT.md`）；
  - 说 **「显示编号」** 给微信会话或当前软件的按钮标上透明编号，再说 **「第三个 / 点 5」**；
  - 微信可以口述回复：先核对收件人和原文，**你说「确认发送」才会发出**；浏览器可以语音搜索、打开网址和书签。
- **浏览器标签页、微信输入框与微信滚屏（v6.3.1）**：
  - 说 **「下一个标签 / 上一个标签 / 第三个标签 / 最后一个标签」** 切换已打开浏览器的标签页，切完读回标签栏核对；
  - 说 **「微信输入框 / 聚焦输入框」** 把光标放进当前微信聊天的输入框：只有一次鼠标左键，不输入、不粘贴、不按回车。先认出「发送」按钮，再点离它至少 80×60 像素的位置；认不出就不点；
  - 切到微信或浏览器后留下一条操控小条，30 秒内（按连续对话时长）直接说 **「上 / 下 / 到底部 / 到顶部」** 翻页，不用再喊唤醒词，已录的个人口令通用。只说「上 / 下」不会把别的窗口抢到前面；
  - 「第一个 ~ 第六个」不带「标签」时照旧选机器人。
- **语音切换常用软件 + 白名单直达微信聊天窗（v6.3.0）**：
  - 说 **「打开微信 / 切浏览器 / 切回欧卡 / 打开 WPS / 回到桌面」** 直接把已打开的软件置前（纯 Win32，不模拟按键；软件没开就如实提示，不会代为启动）；
  - 说 **「微信找张三」** 或 **「打开和张三的聊天」** 切到该聊天窗。**只认本机白名单，找人这一步只切窗、不发送消息**：全程不按 `Enter`、不点发送，只点击与名字完全一致的那一行；读回聊天标题核对无误才显示成功，看不准就停下并说明。画面识别用 Windows 自带的中文 OCR，只在本机内存中进行；
  - 仅在指令面板与阅读小条生效（切软件另含切机器人选单），收音和确认发送时不响应。
- **100% 离线流式「小冰小冰」唤醒 + 10 可逆导航口令个人 DTW 校准 + 个人词表外挂（v6.2.0）**：
  - 基于 `sherpa-onnx v2.0.4` Zipformer KWS + `Silero VAD` 解耦（12x 校准一致 AGC + ≤6x 低增益 VAD），待命 CPU 占用 `< 1%`；
  - 设置窗支持 3 遍 Siri 式个人唤醒校准（`enrollment\`，自动平滑兼容旧「小卡同学」模板不阻断「小冰小冰」唤醒）以及 **10 项可逆导航口令个人 Log-Mel + DTW 校准**（`第一个~第六个 / 上 / 下 / 到底部 / 切换机器人`，彻底移除「发送」和「关闭」，支持单字「上/下」高优势 DTW 放行：`<=0.58` 且次优间距 `>=0.12`）；
  - 启动时读取用户本机 `%LOCALAPPDATA%\OrcaVoice\keywords_custom.txt`（或 `ORCAVOICE_HOME\keywords_custom.txt`）里的机器人别名，私人别名永远留在本机不入开源仓。
- **零句中抢断收音 + 全机器人统一「确认发送」+ 车机级连续对话（v6.2.0）**：
  - `Listening` 收音态彻底移除 `kws_fast_finish` / `kws_fast_needs_you` 句中抢跑，仅保留 4 字紧急逃生词（`取消操作 / 关闭窗口 / 退出小冰 / 退出小卡`），发完正文自然按 Silero VAD 停顿松键；
  - 进入 `PreviewConfirm` / `ConfirmingNeedsYouReply` 武装 **800ms 入态防串音冷却窗**，全机器人统一要求 `tail_flushed` 完整 4 字「确认发送」（禁空 ASR、禁裸 2 字「发送」、禁 DTW 触发发送）；
  - 默认开启 **30 秒连续对话**（可在设置窗切换 `关闭 / 10s / 15s / 30s`）：阅读小条发完自动回归 `ReadingOrcaChat`，主面板/待处理发完自动保持无焦点连续待命窗（绝不抢焦点、绝不自动拉 WeType），说「关闭」秒退。
- **两步无冲突指令面板 + 口令字幕**：
  - 唤醒后弹出无焦点毛玻璃指令面板，动态列出 `orca bot list` 返回的全部机器人（含本机与远端配对主机）；
  - 说完一句即显示识别文字与绿色/琥珀色命令回执，内置语音预卷防止首字吞音，「第一个/第二个」不串号。
- **微信语音 WeType 窗体探活 + 本机 SenseVoiceSmall 无缝兜底**：
  - 选定机器人进入收音态后，自动切中文 HKL、带硬件扫描码触发微信输入法（WeType）语音输入，并通过 Win32 窗体探针实测 `wetype.flutter.setting` 确认激活；
  - 若当前未安装微信输入法或弹窗被系统前景锁拦截，**从 0ms 预录的音频无缝切换至本机 `SenseVoiceSmall` 离线转写**（空闲 60s 自动卸载释放内存），绝不亮假绿灯或交白卷。
- **锁定目标零劫持 + 两步编号原地切页（0 新建窗口）+ 双阅读页极简「上 / 下 / 底部 / 顶部」（v6.1.3）**：
  - 选定目标机器人后说出长正文，即使正文里举例提到其他机器人名称或包含「不是/不对」，也**绝不改派目标或删改正文**，`<50ms` 原文直通发送确认卡；
  - 指令面板与阅读小条均支持直接喊 **「切换机器人 / 切机器人 / 换机器人」**（或点击「切机器人」胶囊）进入 **两步编号切页卡片（`ChoosingBotToOpen`）**，只需说 **「第一个~第六个 / 一号~六号」** 即可在**现有唯一 Orca 主窗口内原地切页（0 新建窗口、绝不误启听写）**；同样保留一步直达 **「打开/切到/换到 + <机器人名/序号>」**；
  - 切换成功后自动进入右下角无焦点毛玻璃 **6 胶囊阅读小条（`上页 | 下页 | 到底 | 切机器人 | 说话 | 关闭`）**，与 Needs-You 阅读卡及指令面板统一支持极简语音 **「上 / 下 / 底部 / 顶部 / 到底部 / 到顶部」**（基于原生 UIA `ScrollPattern` 整页翻页与一键置底/置顶，Needs-You 完整保留「上一个 / 下一个」切任务不冲突，叠加底噪门限、否定词护栏与阅读态 `@算了/@退出/@取消` 延后佐证防误退）。
- **全端 Needs-You 富文本多决策语音审批队列**：
  - 喊 **「查看待处理 / 有没有什么需要我的」** 并发拉取全端机器人待办，单台远端主机离线/超时（5s 硬超时）自动优雅降级并明示离线主机；
  - 眼平居中大号阅读卡完整渲染 Markdown 表格、代码块、嵌套加粗斜体、任务列表、多 `--ask` 决策与多选标记，支持语音「往下翻 / 往上翻 / 下一个 / 第一个 / 其他 / 确认发送」。
- **本机小模型与云端 API 热切**：
  - 支持本机 `Qwen3-0.6B-Q4_K_M`（通过 `llama.cpp` 按需拉起、空闲 60s 自动卸载）与云端 OpenAI-Compatible API（Responses / Chat Completions）热切换；
  - 云端 API Key 使用 Windows **DPAPI**（当前用户密钥）加密保存，不落明文。
- **无焦点毛玻璃浮窗 & 零系统抢键**：
  - 非输入态严格保持 `WS_EX_NOACTIVATE`，绝不抢占当前编辑软件焦点，且彻底不注册全局 `Esc` 热键；
  - 支持配置 `high_risk_bots`（例如 `["OpsBot"]`），对高危生产机器人强制要求「确认发送」二次防误触。

---

## 环境要求与一键自检 / Requirements & Pre-Flight Check

### 1. 硬性环境要求

| 组件 | 最低要求 | 说明 |
| --- | --- | --- |
| **操作系统** | Windows 10 (1903+) 或 Windows 11（**x64**） | 需完整桌面与 WASAPI 麦克风输入；Windows 11 22H2+ 支持原生 Acrylic 毛玻璃 |
| **Rust 工具链** | `rustc` / `cargo` 1.75+（MSVC x86_64） | 用于编译 `src-rust/` 核心（[https://rustup.rs](https://rustup.rs)） |
| **.NET Framework** | Windows 内置 **.NET Framework 4.8 (x64)** | 使用系统自带 `%windir%\Microsoft.NET\Framework64\v4.0.30319\csc.exe` 与 WPF 程序集，**无需安装 Visual Studio** |
| **Orca CLI** | 已安装并登录的 [Orca](https://orca.ai) 桌面端 | 通过 `orca bot list / open / window / orchestration` 动态发现与调度机器人 |
| **sherpa-onnx C API** | **锁定 `sherpa-onnx v2.0.4`**（Windows x64 预编译动态库） | 与核心 45 个 C FFI 结构体 ABI 零错配；将 `sherpa-onnx-c-api.dll` + `onnxruntime.dll` 放至 `libs\` 目录（运行时 `libloading` 动态加载，编译无需 `.lib`） |
| **微信输入法 WeType（可选推荐）** | 微信输入法 Windows 版（开启语音转文字快捷键 `LCtrl+LWin`） | 主听写通道；未安装或未弹起时自动无缝兜底到本机 `SenseVoiceSmall` 离线模型 |
| **llama.cpp（可选）** | `llama-server.exe` Windows x64（CPU/AVX2） | 仅在使用本机 `Qwen3-0.6B` 意图路由时需要；如改用云端 API 可不装 |

### 2. 编译与部署前一键自检（PowerShell）

```powershell
# 1) 检查系统架构与版本
[System.Environment]::OSVersion.Version
[System.Environment]::Is64BitOperatingSystem

# 2) 检查 Rust 工具链与 .NET Framework csc.exe
cargo --version
rustc --version
Test-Path "$env:windir\Microsoft.NET\Framework64\v4.0.30319\csc.exe"

# 3) 检查 Orca CLI 是否就绪并能列出本机/远端机器人
orca --version
orca bot list --json
```

---

## 模型与外部依赖官方下载及目录结构 / Models & Directory Layout

> 本仓库**严禁打包任何二进制 DLL、可执行文件或模型权重**，所有模型均来自官方开源发布页，按下方路径下载放置即可。

### 1. 需下载的官方组件与模型清单

| 组件 / 模型 | 用途 | 官方下载来源 | 放置目录（默认 `%LOCALAPPDATA%\OrcaVoice\` 下） |
| --- | --- | --- | --- |
| **sherpa-onnx Windows x64 DLL（锁定 v2.0.4）** | KWS / VAD / ASR / SenseVoice 推理运行时（ABI 严格对齐 45 个 C 结构体） | [k2-fsa/sherpa-onnx v2.0.4 Release](https://github.com/k2-fsa/sherpa-onnx/releases/tag/v2.0.4)（`sherpa-onnx-v2.0.4-win-x64-shared.tar.bz2`） | `libs\sherpa-onnx-c-api.dll`<br>`libs\onnxruntime.dll` |
| **kws-zipformer-wenetspeech** | 离线唤醒词检测（v7.0 起只管唤醒） | [sherpa-onnx KWS Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/kws-models)（`sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01`） | `models\kws-zipformer\encoder-epoch-12-avg-2-chunk-16-left-64.onnx`<br>`models\kws-zipformer\decoder-epoch-12-avg-2-chunk-16-left-64.onnx`<br>`models\kws-zipformer\joiner-epoch-12-avg-2-chunk-16-left-64.onnx`<br>`models\kws-zipformer\tokens.txt` |
| **Silero VAD** | 低增益语音端点检测 | [sherpa-onnx ASR Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)（`silero_vad.onnx`） | `models\silero-vad\silero_vad.onnx` |
| **SenseVoiceSmall (int8)** | **必装**：唤醒后的整句口令识别（默认引擎），以及 WeType 不可用时的兜底听写 | [sherpa-onnx ASR Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)（`sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17`） | `models\sensevoice-small\model.int8.onnx`<br>`models\sensevoice-small\tokens.txt` |
| **Qwen3-0.6B + llama.cpp（可选）** | 自由说话时的本机轻量意图路由 | [ggml-org/llama.cpp Releases](https://github.com/ggml-org/llama.cpp/releases) + [Qwen/Qwen3-0.6B-GGUF](https://huggingface.co/Qwen/Qwen3-0.6B-GGUF) | `llama\llama-server.exe`（及配套 `ggml*.dll`）<br>`models\qwen3-0.6b\Qwen3-0.6B-Q4_K_M.gguf` |

### 2. 运行目录结构树（默认 `%LOCALAPPDATA%\OrcaVoice\`）

```text
%LOCALAPPDATA%\OrcaVoice\
├── OrcaVoice.exe                         # WPF 无焦点毛玻璃浮窗与系统托盘
├── orcavoice-core.exe                    # Rust 音频流水线、状态机与 Orca 调度核心
├── app-icon-xiaoka.ico                   # build.ps1 由 scripts/generate-icon.cs 自动生成
├── settings.json                         # 首次启动自动生成（可参考 settings.example.json）
├── api_key.dpapi / asr_api_key.dpapi    # 可选：云端意图接口 / 云端语音识别 Key 的 Windows DPAPI 加密文件
├── enrollment\                           # 个人声学校准模板（profile.json + wake_1..3.wav；commands\ 存 12 口令 DTW）
├── logs\                                 # 按日滚动日志（自动保留近 7 天）
├── libs\
│   ├── sherpa-onnx-c-api.dll
│   └── onnxruntime.dll
├── llama\                                # 可选：仅本机 LLM 路由需要
│   ├── llama-server.exe
│   └── ggml*.dll
└── models\
    ├── kws-zipformer\
    │   ├── encoder-epoch-12-avg-2-chunk-16-left-64.onnx
    │   ├── decoder-epoch-12-avg-2-chunk-16-left-64.onnx
    │   ├── joiner-epoch-12-avg-2-chunk-16-left-64.onnx
    │   ├── tokens.txt
    │   └── keywords_wake.txt             # install.ps1 自动复制自 config/keywords_wake.example.txt
    ├── silero-vad\
    │   └── silero_vad.onnx
    ├── sensevoice-small\
    │   ├── model.int8.onnx
    │   └── tokens.txt
    └── qwen3-0.6b\                       # 可选
        └── Qwen3-0.6B-Q4_K_M.gguf
```

> 如希望将程序与模型放在其他盘（例如 `D:\Apps\OrcaVoice`），只需在安装后设置用户环境变量 `ORCAVOICE_HOME=D:\Apps\OrcaVoice`（或在 `settings.json` 中指向该目录）即可。

---

## 仓库源码结构 / Repository Structure

```text
orca-voice/
├── LICENSE                               # 中英双语非商业个人自用许可协议与免责声明
├── README.md                             # 环境要求、模型部署、编译安装与语音口令指南
├── .gitignore                            # 严格忽略编译产物、二进制权重、个人校准与日志
├── build.ps1                             # 一键编译 Rust 核心 + WPF UI + 矢量图标（支持外置 CARGO_TARGET_DIR）
├── install.ps1                           # 一键安装到 %LOCALAPPDATA%\OrcaVoice（不覆盖已有配置）
├── config/
│   ├── settings.example.json             # 通用配置示例（含 continuous_listen_sec、high_risk_bots 与 sender_name）
│   ├── keywords.txt                      # 唤醒词「小冰小冰」4 字叠词拼音变体词表
│   ├── keywords_wake.example.txt         # 唤醒词「小冰小冰」示例词表
│   ├── site_aliases.example.json         # 可选：自定义网址口令示例
│   ├── app_targets.example.json          # 可选：增改语音可切换的软件
│   └── wechat_contacts.example.json      # 可选：微信常用联系人白名单示例（假名）
├── scripts/
│   ├── generate-icon.cs                  # 纯 C# 矢量多分辨率 .ico 生成脚本
│   ├── package-portable-update.ps1       # 构建机一键打 ~2.5MB 极轻便携热更包（含 keywords.txt 与 SHA256SUMS.txt）
│   └── apply-portable-update.ps1         # 主力机验签备份热更新（100% 保留配置、个人校准模板与 keywords_custom.txt）
├── docs/
│   ├── V6_DETERMINISTIC_CONTRACT.md               # v6.0 音频/状态机/三态协议架构契约
│   ├── V61_OPEN_BOT_CONTRACT.md                   # v6.1 锁目标防劫持与机器人窗口协议契约
│   ├── V611_INPLACE_SWITCH_AND_SCROLL_CONTRACT.md # v6.1.1~v6.1.3 原地切页、极简滚屏与口令校准契约
│   ├── V62_XIAOBING_AND_CONTINUOUS_CONTRACT.md    # v6.2.0 小冰小冰唤醒、防误发根治与连续对话契约
│   ├── V63_APP_SWITCH_CONTRACT.md                 # v6.3.0 语音切换软件与白名单直达微信聊天窗契约
│   ├── V631_BROWSER_TAB_AND_WECHAT_CONTROL_CONTRACT.md # v6.3.1 浏览器标签页、微信输入框与滚屏契约
│   └── V70_RUST_ARCHITECTURE_BLUEPRINT.md         # v7.0 四层解耦架构、工具表与安全分级蓝图
├── src-rust/                                      # Rust 核心（v7.0 四层：wake_audio 收音 → asr 识别 → host 规划与安全闸门 → plugins 插件）
└── src-ui/                                        # C# WPF 浮窗、UIA 主窗桥接、设置窗与独立 build.ps1（薄执行器，0 警告编译）
```

---

## 一步步编译、安装与使用 / Build, Install & Usage

### Step 1：拉取源码

```powershell
# GitHub
git clone https://github.com/Terry1321/orca-voice.git
cd orca-voice

# 或 Gitee 镜像
git clone https://gitee.com/Terry1321/orca-voice.git
cd orca-voice
```

### Step 2：编译与运行单元测试

```powershell
# 1) 运行 Rust 单元测试（验证音频 AGC/VAD、口令解析、锁目标不变量与协议解析）
Push-Location src-rust
cargo test --release
Pop-Location

# 2) 一键编译 Rust 核心 + WPF UI + 应用图标（输出至 .\build\）
.\build.ps1
# 若 PowerShell 限制脚本执行，改用：
powershell -ExecutionPolicy Bypass -File .\build.ps1
```

### Step 3：安装到本机目录

```powershell
# 默认安装到 %LOCALAPPDATA%\OrcaVoice，并创建桌面快捷方式（可选加 -EnableAutostart 开机自启）
.\install.ps1 -SkipBuild -CreateDesktopShortcut
```

将上方清单中下载好的 `libs\` DLL 与 `models\` 模型权重放入安装目录对应位置。

### Step 4：启动与 3 遍声音校准

1. 双击桌面 **「小冰小冰」** 快捷方式（或运行 `%LOCALAPPDATA%\OrcaVoice\OrcaVoice.exe`），程序会在右下角系统托盘常驻；
2. 再次双击快捷方式（或右键托盘图标 → **设置**）打开设置窗；
3. 在 **「声音校准」** 标签页按提示自然说 3 遍 **「小冰小冰」** 完成唤醒词个人声学 DTW 校准（不录亦可直接通用 KWS 唤醒）；下方还可选录 **10 个高频可逆导航口令**（`第一个~第六个 / 上 / 下 / 到底部 / 切换机器人`）并配置 **连续对话时长（关闭 / 10s / 15s / 30s 默认）**；
4. 在 **「模型与云端 API」** 标签页选择 **语音识别引擎**（默认本机 SenseVoiceSmall；也可选云端优先，2.5 秒没有结果就用本机），以及 **意图理解引擎**（本机 Qwen3-0.6B 或云端 OpenAI-Compatible API）；
5. （可选）在本机 `%LOCALAPPDATA%\OrcaVoice\keywords_custom.txt`（或 `ORCAVOICE_HOME\keywords_custom.txt`）保留个人机器人别名行：v7.0 只读取行尾 `@名称` 作为机器人的称呼，拼音部分不再使用。

---

## 双机协作：构建机打包 → 主力机一键热更新 / Portable Hot-Update Workflow

若你有一台专门装有 Rust 工具链的**构建机**和一台日常使用的**主力机**（无需重复装 Rust，也无需重复搬运数百 MB 模型权重），可使用内置极轻便携热更脚本：

### 1. 在构建机打包（生成 ~2.5 MB 校验压缩包，零权重）

```powershell
# 自动编译并打包 build\OrcaVoice-v7.1.0-portable-update.zip（含二进制、keywords.txt、热更脚本与 SHA256SUMS.txt）
.\scripts\package-portable-update.ps1 -BuildFirst
```

### 2. 在主力机解压并一键热更新

```powershell
# 解压 OrcaVoice-v7.1.0-portable-update.zip 后在解压目录执行：
powershell -ExecutionPolicy Bypass -File .\apply-portable-update.ps1
```

`apply-portable-update.ps1` 会自动完成：
1. 严格逐项校验 `SHA256SUMS.txt`（任意哈希不符立即中止，零改动）；
2. 将旧版 `OrcaVoice.exe` / `orcavoice-core.exe` 备份到 `<InstallDir>\backup-update-<时间戳>\`；
3. 优雅停止旧进程并覆盖新版二进制，**100% 保留 `settings.json`、`enrollment\`（含唤醒与口令模板）、`keywords_custom.txt`、`site_aliases.json`、`wechat_contacts.json`、`app_targets.json`、已保存的 Key、`models\` 和桌面图标**。旧的 `keywords_cmd.txt` 不再使用，会原样留在原处；
4. 经 `explorer.exe` 脱钩冷启唯一常驻实例。

### 3. 下载 v7.1 的可选声音模型

不下载也能正常使用，只是对应的开关不起作用。脚本在更新包里，也在仓库的 `scripts\` 下：

```powershell
# 降噪（0.5 MB）和声纹（28 MB）；加 -OwnerFocus 再下载「只听主人」（73 MB）
powershell -ExecutionPolicy Bypass -File .\fetch-models.ps1 -InstallDir <安装目录> -OwnerFocus
```

每个文件都核对大小和 SHA-256 后才放进 `models\`；已有同名但内容不同的文件时停止，不覆盖。

---

## 日常语音口令速查表 / Voice Command Cheat Sheet

| 场景 | 语音口令示例 | 效果 |
| --- | --- | --- |
| **全局唤醒** | `小冰小冰`（或自定义快捷键默认 `Ctrl+Alt+Space`） | 弹出无焦点指令面板，列出全部 Orca 机器人 |
| **选定机器人发消息** | `第一个` / `一号` / `选一` / `<机器人名>` / `本机` | 锁定目标并自动开启收音（WeType 或本机 SenseVoiceSmall 兜底） |
| **两步编号原地切页** | 先说 `切换机器人` / `切机器人` / `换机器人`（阅读小条亦可说 `换一个`）<br>→ 再说 `第一个`~`第六个` / `一号`~`六号` | 在现有 Orca 主窗内原地切到该机器人聊天页（0 新建窗口、绝不误启听写）并弹出右下角 6 胶囊阅读小条 |
| **一步直达原地切页** | `打开第一个` / `打开一号` / `打开<机器人名>` / `切到<机器人名>` / `换到<机器人名>` | 直接在现有 Orca 主窗内原地切到该机器人聊天页并进入阅读小条 |
| **切换常用软件** | `打开微信` / `切浏览器` / `切回欧卡` / `打开WPS` / `打开文档` / `回到桌面` | 把已打开的软件置前，成功后进入连续对话窗（设为关闭则休眠）；微信和浏览器会留下操控小条 |
| **浏览器标签页** | `下一个标签` / `上一个标签` / `右边标签` / `第一个标签`~`第八个标签` / `最后一个标签` | 切到已打开的浏览器并换标签，进入浏览器小条 |
| **微信列表与编号** | `微信列表下翻` / `列表上翻` / `显示编号` → `第三个` / `点3` | 滚动左侧会话列表；给可见会话标上透明编号，说编号即打开（编号不抢焦点、不挡鼠标） |
| **微信口述发送** | 微信小条里说 `说话` 或 `帮我回：收到，下午发你` → 核对卡片 → `确认发送` / `填入` / `重说` / `关闭` | 先读出当前聊天标题作为收件人，展示原文；**只有对着卡片说「确认发送」或点按钮才会发出**，说「填入」只放进输入框 |
| **微信输入框与滚屏** | `微信输入框` / `聚焦输入框` / `微信往上滚` / `微信往下滚` / `微信到底部` | 只放光标、不输入不发送；或翻聊天记录，进入微信小条 |
| **浏览器搜索与网址** | `搜索天气预报` / `打开知乎` / `打开书签周报` / `新建标签页` | 在新标签页打开；书签只读本机 Chrome / Edge 各配置的书签文件，重名时列出来让你选 |
| **任意软件编号点击** | `显示编号` → `点 5` / `第五个`；`隐藏编号` | 给当前软件的按钮、链接标号并点击，最多 30 个；关闭、删除、付款、发送、发布、确认类按钮和没有名字的按钮不标号 |
| **操控小条内** | `上` / `下` / `到底部` / `到顶部`，微信小条另可说 `输入框` / `准备打字`，也可直接说 `切浏览器` / `微信找张三` / `关闭` | 翻页或继续切换，无需再喊唤醒词 |
| **直达微信聊天窗** | `微信找张三` / `打开微信找三哥` / `打开和张三的聊天` | 仅限本机白名单，只切窗不发消息 |
| **免手整页翻页阅读** | `上` / `下` / `底部` / `顶部` / `上页` / `下页` / `到底部` / `到顶部`<br>阅读小条内：`切机器人` / `回复` / `说话` / `关闭` | 原生 UIA 整页上下翻页与一键置底/置顶、切其他机器人、直接回复当前机器人（发完自动回归小条）或关闭小条 |
| **收音中控制** | 说完自然停顿 `1.8s` 自动上屏（零句中抢断）<br>紧急逃生口令：`取消操作` / `关闭窗口` / `退出小冰` / `退出小卡` | 自动进入确认预览卡（800ms 入态防串音冷却窗） |
| **预览确认卡** | 全机器人统一完整 4 字 `确认发送`<br>`打开窗口` / `换机器人` / `重说` / `关闭` | 发出消息（发完自动进入连续对话或回归阅读小条）、打开主聊天窗、更换对象或重录 |
| **查看全端待处理** | `查看待处理` / `有没有什么需要我的` / `第零个` | 并发拉取全端 Needs-You 决策队列 |
| **审批待处理卡** | `上` / `下` / `到底部` / `到顶部` / `往下翻` / `往上翻`<br>`上一个` / `下一个`（切待办）· `第一个`~`第六个` / `其他` → `确认发送` | 翻页阅读 Markdown 详情并语音批复回传对应机器人（全部批完自动进入连续对话窗） |

### 可选：微信白名单、自定义软件与网址

以下文件只放在本机 `%LOCALAPPDATA%\OrcaVoice\`（或 `ORCAVOICE_HOME`），**不要提交到仓库**。每次唤醒时重新读取，无需重启。

- `wechat_contacts.json`：参考 `config/wechat_contacts.example.json`。`wechat_name` 必须与微信备注名或群名完全一致，`aliases` 是口头称呼。语音识别常写成同音字，识别不中时看字幕写成了什么，把那个写法加进 `aliases`。没有此文件时，会只读兼容 `%LOCALAPPDATA%\DailyActivity\contacts-rules.json`（若存在）；都没有则不响应找人口令。想两份一起用，在自己的文件里加 `"merge_daily_activity": true`；同一个称呼对应两个人时会拒绝。
- `app_targets.json`：参考 `config/app_targets.example.json`。相同 `id`（`wechat / browser / orca / wps / desktop`）覆盖内置项，新 `id` 需要 `aliases` 与 `processes`。
- `site_aliases.json`：参考 `config/site_aliases.example.json`，把自己的称呼对应到 http/https 网址，说「打开周报」即可。
- 识别提示：v7.0 起唤醒后的每句话都由 SenseVoiceSmall 整句识别，不再使用口令词表。单独说一个字的「上」「下」偶尔会没听清，说「上页」「下页」更稳。
- 微信找人需要 Windows 已安装中文（简体）文字识别组件（中文系统默认自带），并且微信主窗口已登录、没有被其他窗口挡住。备注名里笔画极少的字（如「一」）可能认不出，这时会提示未找到，不会误点。

---

## 隐私与安全承诺 / Privacy & Safety Guarantees

- **音频 100% 本地处理**：麦克风音频仅在本机内存中经过 WASAPI → AGC → Silero VAD → sherpa-onnx KWS/ASR/SenseVoiceSmall 处理，**默认不上传任何音频**；仅当用户主动开启微信输入法听写、配置自己的云端意图接口，或在设置里选择「云端高精度 ASR 优先」时，对应文本或唤醒后的语音才会交给用户自选的服务。
- **凭据加密存储**：云端 API Key 通过 Windows 原生 `CryptProtectData`（DPAPI 当前用户作用域）加密后保存为 `api_key.dpapi`，日志与配置文件零明文密钥。
- **发送必须确认**：语音口令分三级。翻页、切换等可直接执行；填写输入框、向外发送必须先看卡片再确认，云端或本机模型都无权自行发送。微信发送靠点击「发送」按钮，代码中没有回车键；核对标题不一致、输入框已有内容或中途有人操作时一律停止，结果不确定时不会重发。
- **零侵入系统交互**：绝不注册全局 `Esc` 快捷键，非输入态浮窗保持 `WS_EX_NOACTIVATE` 不夺取焦点，不注入外部进程内存。
- **全超时与可控降级**：所有外部 `orca` CLI 子进程均带严格硬超时与主动清理，单机离线或进程异常不会锁死本地桌面。
