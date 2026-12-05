# 视频时间轴 · Video Timeline

**把本地视频变成 AI Agent 可以直接读取的时序画面。** 用同一个时间轴审片、核对切镜、对比多个版本，再把带时间戳的原图、分镜拼图和画面文字交给 Codex。

[English](README.md) · [导出样例](examples/demo-export/READ_FOR_CODEX.md) · [Windows 打包说明](rust/README.md)

![切点审查工作台，同时显示上一镜尾帧、下一镜首帧和各自的原片时间码](docs/images/shot-review.png)

## 适合做什么

- **录完直接生成时序。** 在 Windows 选择显示器、窗口或拖框选区，录制完成后自动打开 MP4，按选项生成带时间戳的 PNG、分镜拼图和 OCR。系统声音和麦克风默认关闭。
- **审查切镜。** 自动检测切点，支持手动增删和移动。并排查看上一镜尾帧和下一镜首帧，检查人物位置、道具和光线。
- **同步对比 A/B 版本。** 输入两版中同一动作的时刻，用同一条进度条查看。可以导出两张原图、各自的时码和审片备注。
- **精准取帧。** 拖动时间轴、逐帧微调或输入时刻。按需导出分镜拼图、原分辨率 PNG 或整个选区的逐帧图。
- **搜画面里的文字。** 可用本地 OCR 识别简体中文、繁体中文和英文。识别结果跟随对应时间点和截图。
- **让 Codex 直接读。** 把导出入口交给 Agent，它能够查看已有图片并引用具体时码。视频处理和 OCR 在本机运行，无需 API Key。

例如，问 Codex「第一处切镜前后，画面文字变了什么？」用自带样片核对，`00:00:00.958333` 的尾帧显示 **SCREEN 01**，`00:00:01.000000` 的首帧显示 **SCREEN 02**。 [样片](examples/demo.mp4) · [分镜拼图](examples/demo-export/sheets/sheet_0001.jpg)

## 快速开始

安装 [Rust](https://rust-lang.org/tools/install/)，将 [FFmpeg 7.1 或更新版本](https://ffmpeg.org/download.html)的 `ffmpeg` 和 `ffprobe` 加入 `PATH`。需要识字时再安装 [Tesseract 5](https://tesseract-ocr.github.io/tessdoc/Installation.html) 和需要的语言包。

```sh
git clone https://github.com/hothihieu1976qb-netizen/video-timeline.git
cd video-timeline
cargo run --locked --release --manifest-path rust/Cargo.toml -- examples/demo.mp4
```

1. 打开或拖入视频。空格播放或暂停，未在输入框编辑时可用方向键逐帧切换。
2. 在「镜头」面板检测和校正切点，在「导出」面板选要生成的图片和文字。
3. 导出完点「复制给 Codex」，粘贴到能读取本地导出目录的聊天里。

程序会生成 `READ_FOR_CODEX.md`、`timeline.json` 和你选择的图片，启用 OCR 时还会生成 `OCR.md`。A/B 导出会记录两边的时码和同步偏移。仓库也附带 [Codex 读取技能](plugin/skills/video-timeline/SKILL.md)。

Windows x64 已实测。录屏使用 Windows 图形捕获，播放器为静音预览。macOS、Linux 共用审片和导出源码，实机验证待补。 [使用与构建说明](rust/README.md)

## 参与项目

欢迎用 Issue 提交兼容性问题、漏切镜头或新功能建议。带上一小段可分享的样片、系统版本、FFmpeg 版本和预期时码，方便复现。

**如果它帮你省了一轮审片，欢迎点个 Star。** 这能让更多做视频和 Agent 工具的人找到它。

[MIT 许可证](LICENSE)
