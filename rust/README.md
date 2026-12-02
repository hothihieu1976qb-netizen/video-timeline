# 视频时间轴 · Rust 版

在本机回看视频、检查切镜、同步比较版本，再把原片时码和截图交给 Codex。

## Windows 试用

启动 `VideoTimeline.exe`。便携目录里的 `tools` 随应用一起保留。转移到另一台 Windows 电脑时，复制整个便携目录。

1. **单片审查**支持播放、暂停、拖动时间轴、输入时刻定位或逐帧微调。空格播放或暂停，左右方向键逐帧切换。点「截帧 PNG」会保存实际显示的原分辨率帧。
2. **镜头**面板中点「检测切点」。时间轴上的竖线可以点击。暂停后可把切点加在当前帧、移动到当前帧或删除。「并排查看首尾帧」打开相邻两镜的画面。导出使用修改后的切点。
3. **A/B 对照**分别打开两版视频，填写 A 和 B 中同一个动作的时刻，再应用同步点。用同一条进度条播放或定位。暂停后可导出当前一组原分辨率截图、两侧时间码、同步量和备注。
4. **OCR** 面板可设置识别语言和识别当前帧，也可勾选在导出时识别。生成的 `OCR.md` 和 `timeline.json` 可以按时间查文字。
5. **导出**面板可选择分镜拼图、原分辨率 PNG 和文字识别。导出完点窗口底部的「复制给 Codex」，粘贴到能够读本地输出目录的对话。

播放器为静音预览。分镜检测用画面变化做初筛，闪光、快速运动与渐变转场需要人工复核。OCR 准确率取决于分辨率、文字大小与背景。

## 开发与运行

应用用 Rust、egui 和系统图形 API 构建。FFmpeg 7.1 或更新版本提供解码和 PNG 输出。Tesseract 5 与相关语言模型提供本地文字识别。

```sh
cargo build --locked --release --manifest-path rust/Cargo.toml
cargo test --locked --manifest-path rust/Cargo.toml
```

将 `ffmpeg` 和 `ffprobe` 加入 PATH，或放在应用旁的 `tools/ffmpeg/`。OCR 使用 PATH 上的 `tesseract`，或应用旁 `tools/tesseract/` 中的程序与 `tessdata/`。Windows 使用 Windows SDK 和 MSVC 构建。macOS、Linux 可使用系统包管理器提供的媒体工具和中文字体。GUI 源码避免平台绑定，Windows 已打包，其他平台仍需实机验证。

Windows 便携打包命令在仓库根目录执行。输入路径分别是含媒体工具二进制的目录和含 Tesseract 及 `tessdata` 的目录。

```powershell
.\build-rust-windows.ps1 -MediaTools C:\your-ffmpeg\bin -OcrTools C:\your-tesseract
```

命令行可以直接在视频上导出。

```sh
video-timeline export example.mp4 output --mode shots --fps 2 --format both --ocr chi_sim+eng
video-timeline compare a.mp4 b.mp4 00:01.400 00:02.100 output-folder
```

定位使用 FFmpeg 的输入寻帧和短预卷，并用显示时间戳选出目标时刻实际显示的帧。连续播放使用同一个解码进程，界面显示缩放帧，PNG 再取源分辨率。切镜分析只传输小图和时间戳。已经分析的切点可以直接用于导出。生成中的导出暂存在临时目录，完成后一次发布结果文件夹。

应用源码为 MIT。第三方工具及语言模型有各自的许可。
