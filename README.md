# OrcaVoice（小卡同学）

> [!CAUTION]
> **许可协议与免责声明（使用前必读） / License & Disclaimer**
> - **免费开源（Source-Available）**，**严禁任何商业用途**（禁止出售、商业集成、SaaS 托管、商业分发或任何直接/间接营利使用）。
> - **仅限个人自用与本机测试**，**禁止用于任何其他用途**（严禁未经授权监听、录音或识别他人语音与隐私信息，严禁任何违法违规行为）。
> - **按「现状」（AS-IS）提供，作者不承担任何法律责任**：作者不对任何使用、误用、二次修改或由此产生的任何直接、间接或法律后果承担任何责任，全部风险与合规责任由使用者自行承担。完整条款见 [LICENSE](./LICENSE)。
>
> *English summary: Free & source-available strictly for **non-commercial personal self-use and local testing only**. No other uses permitted. Provided **AS-IS** with no warranty and **zero legal liability** assumed by the author. See [LICENSE](./LICENSE).*

---

## 简介 / Overview

**OrcaVoice（小卡同学 v6.1.1）** 是一款面向 Windows 10/11 的**纯本地语音唤醒与 Orca 多机器人免手调度桌面助手**（Rust 高性能音频/状态机核心 + C# WPF 无焦点毛玻璃浮窗）。

在电脑上安装 Orca 后，无需切窗口、无需动手，喊一声 **「小卡同学」** 即可自动发现本机及已配对远端主机上的全部 Orca 机器人，实现**语音下达任务、原地主窗零新建窗口切换任意机器人聊天页、免手语音整页翻页阅读、富文本审批全端待处理决策（Needs-You）**。

---

## 核心特性 / Key Features

- **100% 离线流式唤醒 + 3 遍 Siri 式个人声学校准**：
  - 基于 `sherpa-onnx` Zipformer KWS + `Silero VAD` 解耦（12x 校准一致 AGC + ≤6x 低增益 VAD），待命 CPU 占用 `< 1%`；
  - 支持在设置窗录制 3 遍个人发音，构建本地 MFCC + DTW 个人声学模板，显著提升低音量/语速变化下的唤醒召回率并抑制环境误唤醒。
- **两步无冲突指令面板 + 车机级实时流式字幕**：
  - 唤醒后弹出无焦点毛玻璃指令面板，动态列出 `orca bot list` 返回的全部机器人（含本机与远端配对主机）；
  - 实时显示 `streaming-zipformer-zh-14M` 流式中文字幕与绿色/琥珀色命令回执，内置 256ms 预卷 + 640ms 尾静音冲刷与多候选序数仲裁，严防首字吞音与「第一个/第二个」串号。
- **微信语音 WeType 窗体探活 + 本机 SenseVoiceSmall 无缝兜底**：
  - 选定机器人进入收音态后，自动切中文 HKL、带硬件扫描码触发微信输入法（WeType）语音输入，并通过 Win32 窗体探针实测 `wetype.flutter.setting` 确认激活；
  - 若当前未安装微信输入法或弹窗被系统前景锁拦截，**从 0ms 预录的音频无缝切换至本机 `SenseVoiceSmall` 离线转写**（空闲 60s 自动卸载释放内存），绝不亮假绿灯或交白卷。
- **锁定目标零劫持 + 原地主窗切页（0 新建窗口）+ 免手整页翻页阅读小条（v6.1.1）**：
  - 选定目标机器人后说出长正文，即使正文里举例提到其他机器人名称或包含「不是/不对」，也**绝不改派目标或删改正文**，`<50ms` 原文直通发送确认卡；
  - 指令面板支持直接喊 **「打开第一个 / 打开<机器人名> / 切到<机器人名>」** 或点击行右侧「打开」，以及预览卡/发完 Toast 喊 **「打开窗口」**，通过 `orca window focus main` + 原生 .NET `UIAutomationClient` 在**现有唯一 Orca 主窗口内原地切页（0 新建窗口）**；
  - 切换成功后自动进入右下角无焦点毛玻璃 **阅读小条（`ReadingOrcaChat`）**，支持连续语音 **「往上滚 / 往下滚 / 下一页 / 上一页」**（基于原生 UIA `ScrollPattern` 整页上下翻页，光标在输入框内同样生效、零鼠标劫持）、**「切到<机器人名>」** 原地再切、**「回复 / 说话」** 直接锁该机器人开麦，35 秒无操作自动收起；唤醒指令面板亦可直接喊「往下滚 / 往上滚」即刻翻页。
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
| **sherpa-onnx C API** | `sherpa-onnx` Windows x64 预编译动态库 | `sherpa-onnx-c-api.dll` + `onnxruntime.dll` 放至 `libs\` 目录（运行时 `libloading` 动态加载，编译无需 `.lib`） |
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
| **sherpa-onnx Windows x64 DLL** | KWS / VAD / ASR / SenseVoice 推理运行时 | [k2-fsa/sherpa-onnx Releases](https://github.com/k2-fsa/sherpa-onnx/releases)（`sherpa-onnx-*-win-x64-shared.tar.bz2`） | `libs\sherpa-onnx-c-api.dll`<br>`libs\onnxruntime.dll` |
| **kws-zipformer-wenetspeech** | 离线唤醒词与指令词检测 | [sherpa-onnx KWS Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/kws-models)（`sherpa-onnx-kws-zipformer-wenetspeech-3.3M-2024-01-01`） | `models\kws-zipformer\encoder-epoch-12-avg-2-chunk-16-left-64.onnx`<br>`models\kws-zipformer\decoder-epoch-12-avg-2-chunk-16-left-64.onnx`<br>`models\kws-zipformer\joiner-epoch-12-avg-2-chunk-16-left-64.onnx`<br>`models\kws-zipformer\tokens.txt` |
| **Silero VAD** | 低增益语音端点检测 | [sherpa-onnx ASR Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)（`silero_vad.onnx`） | `models\silero-vad\silero_vad.onnx` |
| **streaming-zipformer-zh-14M** | 指令面板车机级实时中文流式字幕 | [sherpa-onnx ASR Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)（`sherpa-onnx-streaming-zipformer-zh-14M-2023-02-23`） | `models\asr-streaming-zh\sherpa-onnx-streaming-zipformer-zh-14M-2023-02-23\`（`encoder/decoder/joiner*.int8.onnx` + `tokens.txt`） |
| **SenseVoiceSmall (int8)** | WeType 不可用时的本机离线高精度兜底听写 | [sherpa-onnx ASR Releases](https://github.com/k2-fsa/sherpa-onnx/releases/tag/asr-models)（`sherpa-onnx-sense-voice-zh-en-ja-ko-yue-2024-07-17`） | `models\sensevoice-small\model.int8.onnx`<br>`models\sensevoice-small\tokens.txt` |
| **Qwen3-0.6B + llama.cpp（可选）** | 自由说话时的本机轻量意图路由 | [ggml-org/llama.cpp Releases](https://github.com/ggml-org/llama.cpp/releases) + [Qwen/Qwen3-0.6B-GGUF](https://huggingface.co/Qwen/Qwen3-0.6B-GGUF) | `llama\llama-server.exe`（及配套 `ggml*.dll`）<br>`models\qwen3-0.6b\Qwen3-0.6B-Q4_K_M.gguf` |

### 2. 运行目录结构树（默认 `%LOCALAPPDATA%\OrcaVoice\`）

```text
%LOCALAPPDATA%\OrcaVoice\
├── OrcaVoice.exe                         # WPF 无焦点毛玻璃浮窗与系统托盘
├── orcavoice-core.exe                    # Rust 音频流水线、状态机与 Orca 调度核心
├── app-icon-xiaoka.ico                   # build.ps1 由 scripts/generate-icon.cs 自动生成
├── settings.json                         # 首次启动自动生成（可参考 settings.example.json）
├── api_key.dpapi                         # 可选：云端 API Key 的 Windows DPAPI 加密文件
├── enrollment\                           # 3 遍个人唤醒校准模板（profile.json + wake_1..3.wav）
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
    │   ├── keywords_wake.txt             # install.ps1 自动复制自 config/keywords_wake.example.txt
    │   └── keywords_cmd.txt              # install.ps1 自动复制自 config/keywords_cmd.example.txt
    ├── silero-vad\
    │   └── silero_vad.onnx
    ├── asr-streaming-zh\
    │   └── sherpa-onnx-streaming-zipformer-zh-14M-2023-02-23\
    │       ├── encoder-epoch-99-avg-1.int8.onnx
    │       ├── decoder-epoch-99-avg-1.int8.onnx
    │       ├── joiner-epoch-99-avg-1.int8.onnx
    │       └── tokens.txt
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
├── build.ps1                             # 一键编译 Rust 核心 + WPF UI + 矢量图标
├── install.ps1                           # 一键安装到 %LOCALAPPDATA%\OrcaVoice（不覆盖已有配置）
├── config/
│   ├── settings.example.json             # 通用配置示例（含 high_risk_bots 与 sender_name）
│   ├── keywords_wake.example.txt         # 唤醒词「小卡同学」拼音变体词表
│   └── keywords_cmd.example.txt          # 通用指令词与示例机器人拼音词表
├── scripts/
│   └── generate-icon.cs                  # 纯 C# 矢量多分辨率 .ico 生成脚本
├── docs/
│   ├── V6_DETERMINISTIC_CONTRACT.md               # v6.0 音频/状态机/三态协议架构契约
│   ├── V61_OPEN_BOT_CONTRACT.md                   # v6.1 锁目标防劫持与机器人窗口协议契约
│   └── V611_INPLACE_SWITCH_AND_SCROLL_CONTRACT.md # v6.1.1 原地主窗切页与免手整页滚动契约
├── src-rust/                                      # Rust 核心（Cargo.toml + 25 个聚焦模块 + 单元测试）
└── src-ui/                                        # C# WPF 浮窗、UIA 主窗桥接与设置窗源码（14 个模块，0 警告编译）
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

1. 双击桌面 **「小卡同学」** 快捷方式（或运行 `%LOCALAPPDATA%\OrcaVoice\OrcaVoice.exe`），程序会在右下角系统托盘常驻；
2. 再次双击快捷方式（或右键托盘图标 → **设置**）打开设置窗；
3. 在 **「声音校准」** 标签页按提示自然说 3 遍 **「小卡同学」**，完成个人声学 DTW 模板校准；
4. 在 **「模型与云端 API」** 标签页按需选择 **本机离线（Qwen3-0.6B）** 或配置 **云端 OpenAI-Compatible API**；
5. （可选）编辑 `%LOCALAPPDATA%\OrcaVoice\settings.json`：
   - 修改 `high_risk_bots`（例如 `["OpsBot", "你的生产机器人名"]`），为高危机器人开启「确认发送」二次口令保护；
   - 如希望用 KWS 极速匹配自己的中文机器人名，可按 `config/keywords_cmd.example.txt` 末尾格式向 `models\kws-zipformer\keywords_cmd.txt` 追加拼音行（不改也可通过流式 ASR 动态识别 `orca bot list` 中的全部机器人名，或直接喊「第一个~第六个」）。

---

## 日常语音口令速查表 / Voice Command Cheat Sheet

| 场景 | 语音口令示例 | 效果 |
| --- | --- | --- |
| **全局唤醒** | `小卡同学`（或自定义快捷键默认 `Ctrl+Alt+Space`） | 弹出无焦点指令面板，列出全部 Orca 机器人 |
| **选定机器人发消息** | `第一个` / `一号` / `选一` / `<机器人名>` / `本机` | 锁定目标并自动开启收音（WeType 或本机 SenseVoiceSmall 兜底） |
| **原地切到聊天页** | `打开第一个` / `打开一号` / `打开<机器人名>` / `切到<机器人名>` | 在现有 Orca 主窗内原地切到该机器人聊天页（0 新建窗口）并弹出右下角无焦点阅读小条 |
| **免手整页翻页阅读** | `往下滚` / `往上滚` / `下一页` / `上一页`（指令面板或阅读小条均可用）<br>阅读小条内：`回复` / `说话` / `切到<机器人名>` / `关闭` | 原生 UIA 整页上下翻页、直接回复当前机器人、原地切其他机器人或关闭小条（35s 自动收起；否定词如「别往下滚 / 不要回复」严格屏蔽） |
| **收音中控制** | 说完停顿 `1.8s` 自动上屏；或喊 `说完了` / `发出去`<br>逃生口令：`关闭窗口` / `取消发送` / `切换机器人` | 自动进入确认预览卡（收音态禁用 2 字「取消/关闭」防误退） |
| **预览确认卡** | `发送` / `发出去`（高危机器人需说 `确认发送`）<br>`打开窗口` / `换机器人` / `重说` / `关闭` | 发出消息、打开该机器人主聊天窗、更换对象或重录（支持直接鼠标改字） |
| **查看全端待处理** | `查看待处理` / `有没有什么需要我的` / `第零个` | 并发拉取全端 Needs-You 决策队列 |
| **审批待处理卡** | `往下翻` / `往上翻` / `下一个` / `上一个`<br>`第一个`~`第六个` / `其他`（自定义语音回复）→ `发送` | 翻页阅读 Markdown 详情并语音批复回传对应机器人 |

---

## 隐私与安全承诺 / Privacy & Safety Guarantees

- **音频 100% 本地处理**：麦克风音频仅在本机内存中经过 WASAPI → AGC → Silero VAD → sherpa-onnx KWS/ASR/SenseVoiceSmall 处理，**绝不向作者或任何第三方服务器上传音频**；仅当用户主动开启微信输入法听写或配置自己的云端路由 API 时，由用户自选组件处理对应文本/语音。
- **凭据加密存储**：云端 API Key 通过 Windows 原生 `CryptProtectData`（DPAPI 当前用户作用域）加密后保存为 `api_key.dpapi`，日志与配置文件零明文密钥。
- **零侵入系统交互**：绝不注册全局 `Esc` 快捷键，非输入态浮窗保持 `WS_EX_NOACTIVATE` 不夺取焦点，不注入外部进程内存。
- **全超时与可控降级**：所有外部 `orca` CLI 子进程均带严格硬超时与主动清理，单机离线或进程异常不会锁死本地桌面。
