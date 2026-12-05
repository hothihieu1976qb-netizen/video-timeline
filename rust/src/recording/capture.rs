use anyhow::{Context, Result, bail, ensure};
use image::{RgbaImage, imageops::FilterType};
use std::{
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use windows_capture::{
    capture::{CaptureControl, Context as CaptureContext, GraphicsCaptureApiHandler},
    frame::Frame,
    graphics_capture_api::InternalCaptureControl,
    monitor::Monitor,
    settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings,
        GraphicsCaptureItemType, MinimumUpdateIntervalSettings, SecondaryWindowSettings, Settings,
    },
    window::Window,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    Monitor(Monitor),
    Window(Window),
}

impl TryInto<GraphicsCaptureItemType> for Source {
    type Error = anyhow::Error;

    fn try_into(self) -> Result<GraphicsCaptureItemType> {
        Ok(match self {
            Self::Monitor(monitor) => monitor.try_into()?,
            Self::Window(window) => window.try_into()?,
        })
    }
}

#[derive(Default)]
pub struct Sources {
    pub monitors: Vec<(Source, String)>,
    pub windows: Vec<(Source, String)>,
}

impl Sources {
    pub fn enumerate() -> Result<Self> {
        let monitors = Monitor::enumerate()?
            .into_iter()
            .enumerate()
            .map(|(i, monitor)| {
                let name = monitor
                    .name()
                    .ok()
                    .filter(|name| !name.trim().is_empty())
                    .unwrap_or_else(|| "显示器".into());
                let title = match (monitor.width(), monitor.height()) {
                    (Ok(width), Ok(height)) => format!("{} · {name} · {width} × {height}", i + 1),
                    _ => format!("{} · {name}", i + 1),
                };
                (Source::Monitor(monitor), title)
            })
            .collect();
        let windows = Window::enumerate()?
            .into_iter()
            .filter(|window| {
                window
                    .process_id()
                    .is_ok_and(|pid| pid != std::process::id())
            })
            .filter_map(|window| {
                let title = window.title().ok()?.trim().to_owned();
                (!title.is_empty()).then_some((Source::Window(window), title))
            })
            .collect();
        Ok(Self { monitors, windows })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Crop {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Crop {
    fn resolve(self, width: u32, height: u32) -> Result<Self> {
        ensure!(
            self.width >= 2
                && self.height >= 2
                && self.x.saturating_add(self.width) <= width
                && self.y.saturating_add(self.height) <= height,
            "录制尺寸已变化或选区无效，请重新预览并选择范围"
        );
        Ok(self)
    }
}

pub(super) struct Picture {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

#[derive(Default)]
struct Mailbox {
    picture: Option<Picture>,
    recycled: Vec<u8>,
}

struct Handler {
    flags: Flags,
    crop: Option<Crop>,
    last: Option<Instant>,
}

struct Flags {
    mailbox: Arc<Mutex<Mailbox>>,
    crop: Option<Crop>,
    spacing: Duration,
}

impl GraphicsCaptureApiHandler for Handler {
    type Flags = Flags;
    type Error = anyhow::Error;

    fn new(ctx: CaptureContext<Flags>) -> Result<Self> {
        Ok(Self {
            flags: ctx.flags,
            crop: None,
            last: None,
        })
    }

    fn on_frame_arrived(&mut self, frame: &mut Frame, _: InternalCaptureControl) -> Result<()> {
        let now = Instant::now();
        if self
            .last
            .is_some_and(|last| now - last < self.flags.spacing)
        {
            return Ok(());
        }
        let (width, height) = (frame.width(), frame.height());
        let region = self.crop.or(self.flags.crop).unwrap_or(Crop {
            x: 0,
            y: 0,
            width,
            height,
        });
        let region = region.resolve(width, height)?;
        self.crop = Some(region);
        let mut pixels = frame.buffer_crop(
            region.x,
            region.y,
            region.x + region.width,
            region.y + region.height,
        )?;
        let row_bytes = region.width as usize * 4;
        let pitch = pixels.row_pitch() as usize;
        let mut data = {
            let mut mailbox = self.flags.mailbox.lock().unwrap();
            mailbox.picture.take().map_or_else(
                || std::mem::take(&mut mailbox.recycled),
                |picture| picture.data,
            )
        };
        data.resize(row_bytes * region.height as usize, 0);
        let raw = pixels.as_raw_buffer();
        if pitch == row_bytes {
            data.copy_from_slice(raw);
        } else {
            for (src, dst) in raw
                .chunks_exact(pitch)
                .zip(data.chunks_exact_mut(row_bytes))
            {
                dst.copy_from_slice(&src[..row_bytes]);
            }
        }
        self.flags.mailbox.lock().unwrap().picture = Some(Picture {
            width: region.width,
            height: region.height,
            data,
        });
        self.last = Some(now);
        Ok(())
    }
}

pub(super) struct Live {
    control: Option<CaptureControl<Handler, anyhow::Error>>,
    mailbox: Arc<Mutex<Mailbox>>,
}

impl Live {
    pub fn start(source: Source, crop: Option<Crop>, cursor: bool, fps: u32) -> Result<Self> {
        let mailbox = Arc::new(Mutex::new(Mailbox::default()));
        let flags = Flags {
            mailbox: mailbox.clone(),
            crop,
            // Allow small compositor jitter at refresh rates equal to the requested frame rate.
            spacing: Duration::from_micros(900_000 / u64::from(fps)),
        };
        let cursor = if cursor {
            CursorCaptureSettings::Default
        } else {
            CursorCaptureSettings::WithoutCursor
        };
        let control = Handler::start_free_threaded(Settings::new(
            source,
            cursor,
            DrawBorderSettings::Default,
            SecondaryWindowSettings::Default,
            MinimumUpdateIntervalSettings::Default,
            DirtyRegionSettings::Default,
            ColorFormat::Bgra8,
            flags,
        ))
        .map_err(|error| anyhow::anyhow!("Windows 屏幕捕获启动失败：{error}"))?;
        Ok(Self {
            control: Some(control),
            mailbox,
        })
    }

    pub fn first(&self, cancelled: impl Fn() -> bool) -> Result<Picture> {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(5) {
            ensure!(!cancelled(), "已取消录制");
            if let Some(picture) = self.mailbox.lock().unwrap().picture.take() {
                return Ok(picture);
            }
            ensure!(!self.finished(), "捕获目标已关闭或退出");
            thread::sleep(Duration::from_millis(12));
        }
        bail!("5 秒内没有收到录屏画面。请确认窗口可见、未最小化，然后重试")
    }

    pub fn update(&self, previous: &mut Picture) {
        let mut mailbox = self.mailbox.lock().unwrap();
        if let Some(picture) = mailbox.picture.take() {
            mailbox.recycled = std::mem::replace(previous, picture).data;
        }
    }

    pub fn finished(&self) -> bool {
        self.control
            .as_ref()
            .is_none_or(CaptureControl::is_finished)
    }

    pub fn stop(mut self) -> Result<()> {
        self.end()
    }

    fn end(&mut self) -> Result<()> {
        if let Some(control) = self.control.take() {
            let result = if control.is_finished() {
                control.wait()
            } else {
                control.stop()
            };
            result.map_err(|error| anyhow::anyhow!("屏幕捕获结束：{error}"))?;
        }
        Ok(())
    }
}

impl Drop for Live {
    fn drop(&mut self) {
        let _ = self.end();
    }
}

pub fn snapshot(source: Source, cursor: bool) -> Result<(RgbaImage, [u32; 2])> {
    let capture = Live::start(source, None, cursor, 15)?;
    let mut picture = capture.first(|| false)?;
    capture.stop()?;
    for pixel in picture.data.chunks_exact_mut(4) {
        pixel.swap(0, 2);
        pixel[3] = 255;
    }
    let size = [picture.width, picture.height];
    let image = RgbaImage::from_raw(picture.width, picture.height, picture.data)
        .context("预览像素尺寸无效")?;
    let image = image::DynamicImage::ImageRgba8(image)
        .resize(900, 560, FilterType::Triangle)
        .into_rgba8();
    Ok((image, size))
}
