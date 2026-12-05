mod audio;
mod capture;

use crate::media;
use anyhow::{Context, Result, bail, ensure};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, Instant},
};
use tempfile::{Builder, TempPath};
use windows_sys::Win32::{
    System::Performance::{QueryPerformanceCounter, QueryPerformanceFrequency},
    UI::{
        Input::KeyboardAndMouse::{
            MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
        },
        WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW, WM_HOTKEY},
    },
};

pub use capture::{Crop, Source, Sources, snapshot};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Quality {
    Standard,
    High,
}

pub struct Settings {
    pub source: Source,
    pub crop: Option<Crop>,
    pub fps: u32,
    pub quality: Quality,
    pub cursor: bool,
    pub system_audio: bool,
    pub microphone: bool,
    pub delay: Duration,
    pub limit: Option<Duration>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Pause,
    Stop,
}

pub enum Event {
    Hotkeys { pause: bool, stop: bool },
    Starting,
    Waiting(Duration),
    Active { elapsed: Duration, paused: bool },
    Finalizing,
    Finished(Result<Draft>),
}

pub struct Draft {
    video: TempPath,
    pub notice: Option<String>,
}

impl Draft {
    pub fn save(&self, target: &Path) -> Result<PathBuf> {
        let parent = target.parent().context("录制保存路径无效")?;
        ensure!(!target.try_exists()?, "目标文件已存在，请选择一个新文件名");
        // A link publishes the finalized MP4 without moving its bytes on the same volume.
        if fs::hard_link(&self.video, target).is_err() {
            ensure!(!target.try_exists()?, "目标文件已存在，请选择一个新文件名");
            // Copy onto the destination volume first so the final path never exposes a partial file.
            let staged = Builder::new()
                .prefix(".video-timeline-save-")
                .tempfile_in(parent)?
                .into_temp_path();
            fs::copy(&self.video, &staged).context("无法将录屏写入目标目录")?;
            staged
                .persist_noclobber(target)
                .context("无法发布录屏文件")?;
        }
        Ok(target.to_owned())
    }
}

pub struct Session {
    actions: Sender<Action>,
    pub events: Receiver<Event>,
}

impl Session {
    pub fn start(settings: Settings) -> Self {
        let (actions, commands) = mpsc::channel();
        let (events, results) = mpsc::channel();
        thread::spawn(move || {
            let result = record(settings, commands, &events);
            let _ = events.send(Event::Finished(result));
        });
        Self {
            actions,
            events: results,
        }
    }

    pub fn send(&self, action: Action) {
        let _ = self.actions.send(action);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.send(Action::Stop);
    }
}

struct Hotkeys {
    pause: bool,
    stop: bool,
}

impl Hotkeys {
    fn register() -> Self {
        let modifiers = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        // Register on this worker's message queue. No window or keyboard hook is needed.
        unsafe {
            Self {
                pause: RegisterHotKey(std::ptr::null_mut(), 1, modifiers, u32::from(b'P')) != 0,
                stop: RegisterHotKey(std::ptr::null_mut(), 2, modifiers, u32::from(b'R')) != 0,
            }
        }
    }

    fn next(&self) -> Option<Action> {
        let mut message = MSG::default();
        // Peek only this thread's hotkey messages.
        if unsafe {
            PeekMessageW(
                &mut message,
                std::ptr::null_mut(),
                WM_HOTKEY,
                WM_HOTKEY,
                PM_REMOVE,
            )
        } == 0
        {
            return None;
        }
        match message.wParam {
            1 => Some(Action::Pause),
            2 => Some(Action::Stop),
            _ => None,
        }
    }
}

impl Drop for Hotkeys {
    fn drop(&mut self) {
        unsafe {
            if self.pause {
                UnregisterHotKey(std::ptr::null_mut(), 1);
            }
            if self.stop {
                UnregisterHotKey(std::ptr::null_mut(), 2);
            }
        }
    }
}

fn next_action(hotkeys: &Hotkeys, commands: &Receiver<Action>) -> Option<Action> {
    match commands.try_recv() {
        Ok(action) => Some(action),
        Err(mpsc::TryRecvError::Disconnected) => Some(Action::Stop),
        Err(mpsc::TryRecvError::Empty) => hotkeys.next(),
    }
}

const TICKS_PER_SECOND: u64 = 10_000_000;

fn counter_frequency() -> Result<u64> {
    let mut frequency = 0;
    // QueryPerformanceFrequency initializes this output on success.
    ensure!(
        unsafe { QueryPerformanceFrequency(&mut frequency) } != 0 && frequency > 0,
        "无法读取 Windows 录制时钟"
    );
    Ok(frequency as u64)
}

fn counter_ticks(frequency: u64) -> u64 {
    let mut counter = 0;
    unsafe { QueryPerformanceCounter(&mut counter) };
    (counter as u128 * TICKS_PER_SECOND as u128 / frequency as u128) as u64
}

#[derive(Clone, Copy)]
struct Span {
    start: u64,
    end: u64,
    offset: u64,
}

struct Clock {
    spans: Vec<Span>,
    start: Option<u64>,
    elapsed: u64,
}

impl Clock {
    fn start(now: u64) -> Self {
        Self {
            spans: Vec::new(),
            start: Some(now),
            elapsed: 0,
        }
    }

    fn pause(&mut self, now: u64) {
        if let Some(start) = self.start.take() {
            self.spans.push(Span {
                start,
                end: now,
                offset: self.elapsed,
            });
            self.elapsed += now.saturating_sub(start);
        }
    }

    fn toggle(&mut self, now: u64) {
        if self.start.is_some() {
            self.pause(now);
        } else {
            self.start = Some(now);
        }
    }

    fn elapsed(&self, now: u64) -> u64 {
        self.elapsed + self.start.map_or(0, |start| now.saturating_sub(start))
    }

    fn spans(&self) -> impl Iterator<Item = Span> + '_ {
        self.spans
            .iter()
            .copied()
            .chain(self.start.map(|start| Span {
                start,
                end: u64::MAX,
                offset: self.elapsed,
            }))
    }
}

struct Encoder {
    process: Child,
    input: Option<ChildStdin>,
}

impl Encoder {
    fn start(path: &Path, size: (u32, u32), fps: u32, quality: Quality) -> Result<Self> {
        let (width, height) = size;
        let dimensions = format!("{width}x{height}");
        let frame_rate = fps.to_string();
        let pixels_per_second = u64::from(width) * u64::from(height) * u64::from(fps);
        let bitrate = (pixels_per_second
            * match quality {
                Quality::Standard => 12,
                Quality::High => 24,
            }
            / 100)
            .clamp(1_000_000, 85_000_000)
            .to_string();
        let crf = match quality {
            Quality::Standard => "23",
            Quality::High => "17",
        };
        let hardware = ["-c:v", "h264_mf", "-hw_encoding", "1", "-b:v", &bitrate];
        let software = [
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-crf",
            crf,
            "-threads",
            "4",
        ];
        let fallback = ["-c:v", "h264_mf", "-hw_encoding", "0", "-b:v", &bitrate];
        let mut errors = Vec::new();
        let mut codec = None;
        // Test the requested resolution and rate because installed hardware varies.
        for candidate in [
            hardware.as_slice(),
            software.as_slice(),
            fallback.as_slice(),
        ] {
            let test = format!(
                "color=s={}x{}:r={fps}",
                width.next_multiple_of(2),
                height.next_multiple_of(2)
            );
            match media::run(
                media::command("ffmpeg")
                    .args([
                        "-v",
                        "error",
                        "-f",
                        "lavfi",
                        "-i",
                        &test,
                        "-frames:v",
                        "1",
                        "-pix_fmt",
                        "yuv420p",
                    ])
                    .args(candidate)
                    .args(["-f", "null", "-"]),
                "FFmpeg",
            ) {
                Ok(_) => {
                    codec = Some(candidate);
                    break;
                }
                Err(error) => errors.push(error.to_string()),
            }
        }
        let codec = codec.with_context(|| {
            format!(
                "无法为 {dimensions} / {fps} fps 启动 H.264 编码\n{}",
                errors.join("\n")
            )
        })?;
        let mut process = media::command("ffmpeg")
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-y",
                "-nostdin",
                "-f",
                "rawvideo",
                "-pixel_format",
                "bgra",
                "-video_size",
                &dimensions,
                "-framerate",
                &frame_rate,
                "-i",
                "pipe:0",
                "-an",
                "-filter_threads",
                "2",
                "-vf",
                "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                "-pix_fmt",
                "yuv420p",
            ])
            .args(codec)
            .args(["-f", "mp4"])
            .arg(path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .context("无法启动录屏编码器")?;
        let input = process.stdin.take();
        Ok(Self { process, input })
    }

    fn write(&mut self, frame: &[u8]) -> Result<()> {
        self.input
            .as_mut()
            .context("编码器输入已经关闭")?
            .write_all(frame)
            .context("录制画面写入失败")
    }

    fn finish(mut self) -> Result<()> {
        self.input.take();
        let output = self.process.wait_with_output()?;
        ensure!(
            output.status.success(),
            "录屏保存失败：{}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
        Ok(())
    }
}

fn record(settings: Settings, commands: Receiver<Action>, events: &Sender<Event>) -> Result<Draft> {
    ensure!(
        [15, 24, 25, 30, 50, 60].contains(&settings.fps),
        "录制帧率无效"
    );
    let parent = std::env::temp_dir();
    let temp = || -> Result<TempPath> {
        Ok(Builder::new()
            .prefix(".video-timeline-recording-")
            .suffix(".mp4")
            .tempfile_in(&parent)?
            .into_temp_path())
    };
    let hotkeys = Hotkeys::register();
    let _ = events.send(Event::Hotkeys {
        pause: hotkeys.pause,
        stop: hotkeys.stop,
    });
    let mut notice =
        (!hotkeys.pause || !hotkeys.stop).then(|| "部分录屏快捷键被其他程序占用。".to_owned());
    let deadline = Instant::now() + settings.delay;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if next_action(&hotkeys, &commands) == Some(Action::Stop) {
            bail!("已取消录制");
        }
        let _ = events.send(Event::Waiting(remaining));
        thread::sleep(remaining.min(Duration::from_millis(100)));
    }
    let _ = events.send(Event::Starting);
    let capture = capture::Live::start(
        settings.source,
        settings.crop,
        settings.cursor,
        settings.fps,
    )?;
    let mut picture = capture.first(|| next_action(&hotkeys, &commands) == Some(Action::Stop))?;
    let frequency = counter_frequency()?;
    let mut audio = audio::Tracks::setup(&parent, settings.system_audio, settings.microphone)?;
    let video = temp()?;
    let mut encoder = Encoder::start(
        &video,
        (picture.width, picture.height),
        settings.fps,
        settings.quality,
    )?;
    if next_action(&hotkeys, &commands) == Some(Action::Stop) {
        let _ = encoder.finish();
        bail!("已取消录制");
    }
    if let Err(error) = audio.start() {
        let _ = encoder.finish();
        return Err(error);
    }
    let fps = u64::from(settings.fps);
    let limit = settings
        .limit
        .map(|duration| (duration.as_nanos() / 100) as u64);
    let mut clock = Clock::start(counter_ticks(frequency));
    let mut frames_written = 0;
    let mut last_event = 0;
    let mut paused_before = false;
    let mut video_failure = None;
    loop {
        let now = counter_ticks(frequency);
        let action = next_action(&hotkeys, &commands);
        let elapsed = clock.elapsed(now);
        let stop = action == Some(Action::Stop)
            || limit.is_some_and(|limit| elapsed >= limit)
            || capture.finished();
        if action == Some(Action::Pause) && !stop {
            clock.toggle(now);
        }
        if stop {
            clock.pause(now);
        }
        if let Err(error) = audio.drain(&clock, now) {
            audio.disable();
            notice = Some(format!("录音设备中断，已继续保存画面。{error:#}"));
        }
        let elapsed = limit.map_or(elapsed, |limit| elapsed.min(limit));
        let paused = clock.start.is_none();
        if last_event == 0 || now - last_event >= TICKS_PER_SECOND / 5 || paused != paused_before {
            let _ = events.send(Event::Active {
                elapsed: Duration::from_nanos(elapsed * 100),
                paused,
            });
            last_event = now;
            paused_before = paused;
        }
        let target_frames = if stop || paused {
            (elapsed * fps).div_ceil(TICKS_PER_SECOND).max(1)
        } else {
            elapsed * fps / TICKS_PER_SECOND + 1
        };
        if target_frames.saturating_sub(frames_written) > fps * 3 {
            notice =
                Some("编码速度低于录制帧率，已保存完成的部分。可以降低帧率或缩小录制区域。".into());
            break;
        }
        if frames_written < target_frames {
            capture.update(&mut picture);
            if let Err(error) = encoder.write(&picture.data) {
                video_failure = Some(error);
                break;
            }
            frames_written += 1;
            continue;
        }
        if stop {
            break;
        }
        thread::sleep(Duration::from_millis(4));
    }
    let _ = events.send(Event::Finalizing);
    if let Err(error) = capture.stop() {
        notice = Some(format!("捕获提前结束。{error:#}"));
    }
    encoder.finish()?;
    if let Some(error) = video_failure {
        notice = Some(format!("录制提前结束，已保存完成的部分。{error:#}"));
    }
    ensure!(frames_written > 0, "未录到画面");
    let video = if audio.is_enabled() {
        match temp().and_then(|mixed| {
            audio.mux(&video, &mixed, frames_written as f64 / fps as f64)?;
            Ok(mixed)
        }) {
            Ok(mixed) => mixed,
            Err(error) => {
                notice = Some(format!("录音合并失败，已保留画面。{error:#}"));
                video
            }
        }
    } else {
        video
    };
    Ok(Draft { video, notice })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_time_is_removed_from_video_and_audio_offsets() {
        let mut clock = Clock::start(100);
        clock.toggle(450);
        assert_eq!(clock.elapsed(910), 350);
        clock.toggle(1_030);
        assert_eq!(clock.elapsed(1_080), 400);
        clock.pause(1_080);
        let spans: Vec<_> = clock.spans().map(|s| (s.start, s.end, s.offset)).collect();
        assert_eq!(spans, [(100, 450, 0), (1_030, 1_080, 350)]);
    }

    #[test]
    fn failed_save_keeps_draft_available_for_retry() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let draft = Draft {
            video: tempfile::NamedTempFile::new_in(directory.path())?.into_temp_path(),
            notice: None,
        };
        fs::write(&draft.video, b"recording")?;
        let existing = directory.path().join("existing.mp4");
        fs::write(&existing, b"existing")?;
        assert!(draft.save(&existing).is_err());
        assert_eq!(fs::read(existing)?, b"existing");
        assert!(
            draft
                .save(&directory.path().join("missing").join("video.mp4"))
                .is_err()
        );
        let saved = draft.save(&directory.path().join("saved.mp4"))?;
        drop(draft);
        assert_eq!(fs::read(saved)?, b"recording");
        Ok(())
    }
}
