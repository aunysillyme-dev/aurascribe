<p align="center"><a href="../README.md">English</a> | <b>简体中文</b></p>

# AuraScribe

<picture>
  <source media="(prefers-color-scheme: light)" srcset="readme/wordmark-light.svg">
  <img alt="AuraScribe" src="readme/wordmark-dark.svg" width="960" height="96">
</picture>

**一个开源、快速的全能音视频转写与歌词打轴工具：** 在浏览器、单文件 Rust 命令行（macOS / Linux / Windows）或 MCP 客户端里，将音视频、YouTube、X Spaces 和歌曲转成带说话人姓名的 Markdown、同步 `.lrc`/`.srt` 歌词，并支持本地 SQLite 毫秒级混合检索。自带 Gemini API Key，无需账号，无需订阅。

[打开网页版（一键试玩示例）](https://aurascribe.aunysillyme.dev) · [安装 CLI](#安装与快速上手) · [歌曲歌词同步](#歌曲歌词与-lrc-打轴) · [AI Agent 插件](#ai-agent-与-mcp-插件)

<p align="center">
  <img src="screenshots/web-speech.png" alt="AuraScribe 网页版：3D 声谱可视化、说话人姓名转写、一键导出与播放器" width="880">
</p>

## 为什么做 AuraScribe

以前处理音视频总要在三类工具之间来回切换：本地转文件靠 Whisper 脚本，要说话人区分得开付费云端订阅，做歌曲 `.lrc` 歌词时间轴还得手动对齐。AuraScribe 用一个开源网页版、一个单文件 Rust CLI 和内置 MCP 服务器把这三件事合而为一，全部通过你自己的 Gemini API Key 直连完成，结果保留在本地 SQLite 数据库中。

| 能力对比 | AuraScribe | Whisper CLI | 付费云端转写 | 手动 LRC / SRT 工具 |
| --- | --- | --- | --- | --- |
| **开源免费、自带 Key** | 是（MIT） | 是 | 需订阅 | 不等 |
| **说话人区分 + 专有词库** | 最多 1,000 词条 | 需额外编排 | 支持 | 手动标注 |
| **YouTube / X Spaces / 播客直连** | 内置（`yt-dlp`） | 需先手动下载 | 仅支持上传 | 需先手动下载 |
| **歌曲同步歌词（`.lrc` / `.srt`）** | 自动对齐 + BPM/调性 | 需手动对齐 | 较少支持 | 手动打轴 |
| **本地混合检索（FTS5 + 向量）** | 内置 SQLite | 需外接向量库 | 云端锁定 | 无 |
| **网页版 + CLI + MCP 服务器** | 三端齐全 | 仅 CLI | 仅网页 | 仅桌面或网页 |

| 同步歌词（`.lrc` / `.srt` / 点击跳转） | 本地毫秒级检索与说话人过滤 |
| :---: | :---: |
| <img src="screenshots/web-lyrics.png" alt="AuraScribe 同步歌词界面，显示 BPM、调性、情绪和当前高亮歌词行"> | <img src="screenshots/web-search.png" alt="AuraScribe 转写检索界面，高亮匹配关键词并支持一键跳转播放"> |

## 安装与快速上手

### 1. 网页版（10 秒免配置体验）

打开 **[aurascribe.aunysillyme.dev](https://aurascribe.aunysillyme.dev)**，点击 **Try sample** 即可在无需 API Key 的情况下直接体验说话人改名、关键词检索与歌词点击跳转。处理自己的音视频时再填入 Gemini API Key，浏览器会直接将音频发给 Gemini，不经过第三方中转服务器。

### 2. 命令行与单文件二进制（macOS / Linux / Windows）

使用 Node.js 18+ 直接运行：

```bash
npx aurascribe transcribe interview.mp4 --speakers "主持人,嘉宾" --out transcript.md
```

或安装独立 Rust 二进制（支持自动校验 SHA-256）：

```bash
# macOS 与 Linux
curl -fsSL https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.sh | bash
```

```powershell
# Windows (PowerShell)
irm https://raw.githubusercontent.com/aunysillyme-dev/aurascribe/main/scripts/install.ps1 | iex
```

配置你的 Gemini API Key（可在 Google AI Studio 免费或付费获取）即可开始转写：

```bash
export GEMINI_API_KEY="your-key"
aurascribe transcribe https://x.com/i/spaces/SPACE_ID --index archive.db --save-audio
```

<p align="center">
  <img src="aurascribe-trailer.gif" alt="AuraScribe 命令行转写 X Space 并在毫秒内完成检索的演示" width="880">
</p>

## 核心功能

- **超长音视频自动切片与并发转写：** 超过 14 分钟或 12 MiB 的音频与视频会自动经 `ffmpeg` 转为 16 kHz 单声道并分片并发转写（基于 `gemini-transcribe-1`）。
- **说话人识别与专有词库偏置：** 支持 `--speakers` 候选人名和最多 1,000 条 `--vocab` 自定义术语（项目名、人名、行业缩写），自动合并连续发言。
- **多来源直连：** 支持本地 MP3/WAV/M4A/FLAC/MP4/MKV/WEBM、直链播客，以及借助 `yt-dlp` 直接转写 YouTube、X Spaces、Loom、Vimeo、TikTok 等公开链接。
- **多格式导出：** 支持干净的 Markdown、纯文本、JSON，以及精确时间戳的 SRT / WebVTT 字幕文件。
- **本地 SQLite 混合检索：** 转写时加上 `--index archive.db`，即可用 FTS5 全文检索 + 768 维 `gemini-embedding-001` 语义向量在海量录音里秒查原话与说话人。
- **音频情绪与内容问答（`analyze`）：** 直接让 `gemini-4-hydrogen` 听原始音频，回答语气、停顿、重点强调等问题。

## 歌曲歌词与 LRC 打轴

```bash
aurascribe lyrics Lantern.wav
aurascribe lyrics Lantern.wav --format lrc --save-audio
aurascribe lyrics Lantern.wav --format srt --out captions.srt
```

- 默认生成带估算 BPM、调性、情绪以及 `[Verse]` / `[Chorus]` 分段的结构化 Markdown 歌词。
- 选择 `--format lrc` 或 `--format srt` 会调用 `gemini-transcribe-1` 词级时间戳自动锚定每一行歌词；加 `--save-audio` 同时导出 128 kbps MP3。

## AI Agent 与 MCP 插件

AuraScribe 内置 JSON-RPC 2.0 stdio MCP 服务器（`aurascribe mcp`），开箱支持四大 Agent 生态：

| 平台 | 插件目录 | 提供内容 |
| --- | --- | --- |
| **Claude Code** | [`plugins/claude/`](../plugins/claude/) | 插件清单、`aurascribe` Skill 与 stdio MCP 配置 |
| **Google Antigravity** | [`plugins/antigravity/`](../plugins/antigravity/) | 插件清单、`aurascribe` Skill 与 `mcp_config.json` |
| **OpenAI Codex / Agents** | [`plugins/openai/`](../plugins/openai/) | `SKILL.md`、`mcp.json` 与工具 Schema |
| **Hermes Agent** | [`plugins/hermes/`](../plugins/hermes/) | `SKILL.md` 与 `mcp.json` |

完整参数与 MCP 工具 Schema 请查看 [docs/install.md](install.md)、[docs/formats.md](formats.md) 与 [docs/mcp.md](mcp.md)。

## 许可协议

MIT License · Copyright (c) 2026 Auny LLC and contributors。网页版内置 `@ffmpeg/core`（GPL-2.0-or-later），第三方声明见 [`web/public/third-party-notices.txt`](../web/public/third-party-notices.txt)。
