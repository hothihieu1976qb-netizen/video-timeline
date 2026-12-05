#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod export;
mod media;
#[cfg(windows)]
mod recording;
mod ui;

use anyhow::{Context, Result, bail};
use eframe::egui;
use std::{
    path::{Path, PathBuf},
    sync::atomic::AtomicBool,
};

fn cli(args: &[std::ffi::OsString]) -> Result<()> {
    let source = args.get(1).context("缺少视频文件路径")?;
    let input = media::probe(Path::new(source))?;
    match args[0].to_str() {
        Some("export") => {
            let output = std::path::absolute(args.get(2).context("缺少输出目录")?)?;
            let mut options = export::Options::default();
            let mut flags = args[3..].iter();
            while let Some(key) = flags.next() {
                let key = key.to_str().context("参数编码无效")?;
                let value = flags
                    .next()
                    .and_then(|s| s.to_str())
                    .with_context(|| format!("{key} 缺少值"))?;
                match key {
                    "--mode" => {
                        options.mode = match value {
                            "shots" => export::Mode::Shots,
                            "all" => export::Mode::All,
                            "single" => export::Mode::Single,
                            _ => bail!("--mode 必须是 shots、all 或 single"),
                        }
                    }
                    "--format" => match value {
                        "both" => {}
                        "pngs" => options.sheets = false,
                        "sheets" => options.pngs = false,
                        _ => bail!("--format 必须是 both、pngs 或 sheets"),
                    },
                    "--start" => options.start = media::parse_time(value)?,
                    "--end" => options.end = Some(media::parse_time(value)?),
                    "--fps" => options.fps = value.parse()?,
                    "--sheet-frames" => options.sheet_frames = value.parse()?,
                    "--threshold" => options.threshold = value.parse()?,
                    "--ocr" => options.ocr = Some(value.into()),
                    _ => bail!("未知参数 {key}"),
                }
            }
            let count = export::export(
                &input,
                &output,
                &options,
                None,
                &AtomicBool::new(false),
                |_| {},
            )?;
            println!("{} · {count} frames", output.display());
        }
        Some("preview") => {
            let target = media::parse_time(
                args.get(2)
                    .and_then(|s| s.to_str())
                    .context("缺少预览时间")?,
            )?;
            let output = args.get(3).context("缺少预览 PNG 路径")?;
            let preview = media::Preview::open(&input, target, (input.width, input.height))?;
            preview.picture().image.save(output)?;
            let stamp = preview.picture().stamp;
            let metadata = serde_json::json!({"time_us":stamp.time, "source_pts":stamp.pts});
            std::fs::write(
                Path::new(output).with_extension("json"),
                serde_json::to_vec(&metadata)?,
            )?;
        }
        Some("compare") => {
            let b = media::probe(Path::new(args.get(2).context("缺少 B 视频")?))?;
            let timestamp = |index: usize| {
                media::parse_time(
                    args.get(index)
                        .and_then(|t| t.to_str())
                        .context("缺少同步时刻")?,
                )
            };
            let (at, bt) = (timestamp(3)?, timestamp(4)?);
            media::verify_time(at, &input)?;
            media::verify_time(bt, &b)?;
            let left = media::Preview::open(&input, at, (320, 240))?;
            let right = media::Preview::open(&b, bt, (320, 240))?;
            let parent = Path::new(args.get(5).context("缺少输出目录")?);
            let output = export::comparison(
                (&input, left.picture()),
                (&b, right.picture()),
                bt - at,
                parent,
                "",
                None,
            )?;
            println!("{}", output.display());
        }
        _ => bail!("未知命令"),
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if matches!(
        args.first().and_then(|arg| arg.to_str()),
        Some("export" | "preview" | "compare")
    ) {
        if let Err(error) = cli(&args) {
            eprintln!("{error:#}");
            std::process::exit(1);
        }
        return;
    }
    let path = args.into_iter().next().map(PathBuf::from);
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1320.0, 820.0])
            .with_min_inner_size([960.0, 640.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    if let Err(error) = eframe::run_native(
        "视频时间轴",
        options,
        Box::new(|cc| Ok(Box::new(ui::App::new(cc, path)))),
    ) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
