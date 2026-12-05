# Video Timeline

**Turn a local video into timestamped visual evidence for AI agents.** Review shots, compare edits side by side, and export the exact frames and on-screen text that an agent can reference.

[简体中文](README.zh-CN.md) · [Quick start](#quick-start) · [Sample export](examples/demo-export/READ_FOR_CODEX.md)

![Video Timeline showing the last frame of one shot and the first frame of the next, with their original timecodes and a cut marker on the timeline](docs/images/shot-review.png)

## Why Video Timeline?

When you ask *“What changes at this cut?”*, give the agent the two frames and their original timecodes. In the included [demo](examples/demo.mp4), you can see **SCREEN 01** at `00:00:00.958333` and **SCREEN 02** at `00:00:01.000000`. Both can be verified in the [exported contact sheet](examples/demo-export/sheets/sheet_0001.jpg).

| Workflow | What you get |
| --- | --- |
| **Review a cut** | Automatic cut markers you can add, move, or delete. Compare the outgoing and incoming frames side by side. |
| **Compare versions** | A shared A/B playhead, manual sync points, and an export of both source frames, timecodes, and your review note. |
| **Record and export a timeline** | On Windows, record a display, window, or region. Save the MP4, open it for review, and export the selected PNGs, sheets, and OCR in one flow. |
| **Capture precise frames** | Scrub, step one frame, or enter a time. Export original-resolution PNGs, contact sheets, or a frame-by-frame range. |
| **Find text on screen** | Optional local OCR for English, Simplified Chinese, and Traditional Chinese. Text stays attached to the frame that produced it. |
| **Hand off to an agent** | A Markdown entry point, a JSON timeline, and viewable images. Video processing and OCR run locally without an API key. |

<details>
<summary>See the A/B review workspace</summary>

![Two synchronized video versions on a shared timeline with separate source timecodes and a review note field](docs/images/ab-review.png)

</details>

## Quick start

Install [Rust](https://rust-lang.org/tools/install/) and put `ffmpeg` and `ffprobe` from [FFmpeg 7.1 or later](https://ffmpeg.org/download.html) on your `PATH`. Install [Tesseract 5](https://tesseract-ocr.github.io/tessdoc/Installation.html) and the language packs you need if you want OCR.

```sh
git clone https://github.com/hothihieu1976qb-netizen/video-timeline.git
cd video-timeline
cargo run --locked --release --manifest-path rust/Cargo.toml -- examples/demo.mp4
```

1. Open a local video. Use the playhead to scrub, **Space** to play or pause, and the **arrow keys** to step through frames when a text field is out of focus.
2. Under **镜头** (Shots), detect cuts and review the last frame of a shot next to the first frame of the next shot.
3. Under **导出** (Export), choose the images and OCR you need. After export, select **复制给 Codex** (Copy for Codex) to copy a ready-to-paste prompt.

For a command-line export:

```sh
cargo run --locked --release --manifest-path rust/Cargo.toml -- \
  export examples/demo.mp4 demo-output --mode shots --fps 2 --format both
```

Windows x64 has been tested. The source also targets macOS and Linux, with native testing on those platforms still pending. The desktop interface is currently in Simplified Chinese, and the review player is silent. See the [build and Windows packaging guide](rust/README.md) for installation details.

For screen recording on Windows, select **录屏** (Record), then choose a display, window, or region. You can record system audio or a microphone. Timeline export can run automatically when the recording finishes. Recording frame rate and export sampling rate are separate settings.

## Give the export to an agent

Open the generated `READ_FOR_CODEX.md` in any agent that can read local files and images. Point it to the JSON and the frames you want reviewed:

> Open the timeline and compare the last frame of shot 1 with the first frame of shot 2. Describe the visible changes and cite both source timecodes.

| File | Contents |
| --- | --- |
| [`READ_FOR_CODEX.md`](examples/demo-export/READ_FOR_CODEX.md) | Starting point for the agent |
| [`timeline.json`](examples/demo-export/timeline.json) | Shot intervals, frame timestamps, image paths, and optional OCR |
| [`sheets/`](examples/demo-export/sheets/) | Time-labeled contact sheets for a quick overview |
| `frames/` | Original-resolution PNGs when enabled |
| [`OCR.md`](examples/demo-export/OCR.md) | Searchable text grouped by source timecode |
| `comparison.json` | A/B sync offset, per-version timecodes, screenshots, and review note |

The repository also includes an [optional Codex skill](plugin/skills/video-timeline/SKILL.md). From the repository root, run `codex plugin marketplace add .` to register the local marketplace. After installing the plugin in Codex, invoke `$video-timeline` with an export path.

## Contributing

Issues for codec compatibility, missed cuts, and workflow improvements are welcome. A small shareable clip, the OS, the FFmpeg version, and the expected timecode make a report easier to reproduce.

**If Video Timeline saves you a review pass, give the repository a Star.** It helps other editors and agent builders discover it.

[MIT License](LICENSE)
