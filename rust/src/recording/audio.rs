use super::{Clock, TICKS_PER_SECOND};
use crate::media;
use anyhow::{Context, Result};
use std::{
    fs::File,
    io::{BufWriter, Write},
    path::Path,
};
use tempfile::{Builder, TempPath};
use wasapi::{
    AudioCaptureClient, AudioClient, DeviceEnumerator, Direction, SampleType, StreamMode,
    WaveFormat,
};

const RATE: u64 = 48_000;
const FRAME_BYTES: usize = 4;

struct Com;

impl Com {
    fn start() -> Result<Self> {
        wasapi::initialize_mta()
            .ok()
            .context("无法初始化 Windows 录音")?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // All items were created on this worker's MTA and are dropped first.
        unsafe { wasapi::deinitialize() };
    }
}

struct Track {
    capture: AudioCaptureClient,
    client: AudioClient,
    output: BufWriter<File>,
    path: TempPath,
    samples: Vec<u8>,
    written: u64,
}

impl Track {
    fn new(folder: &Path, source: Direction) -> Result<Self> {
        let device = DeviceEnumerator::new()?.get_default_device(source)?;
        let mut client = device.get_iaudioclient()?;
        let format = WaveFormat::new(16, 16, SampleType::Int, RATE as usize, 2, None);
        client.initialize_client(
            &format,
            Direction::Capture,
            StreamMode::PollingShared {
                autoconvert: true,
                buffer_duration_hns: 2_000_000,
            },
            None,
        )?;
        let capture = client.get_audiocaptureclient()?;
        let (file, path) = Builder::new()
            .prefix(".video-timeline-audio-")
            .tempfile_in(folder)?
            .into_parts();
        Ok(Self {
            capture,
            client,
            output: BufWriter::new(file),
            path,
            samples: Vec::new(),
            written: 0,
        })
    }

    fn drain(&mut self, clock: &Clock, now: u64) -> Result<()> {
        while let Some(size) = self
            .capture
            .get_next_packet_size()?
            .filter(|size| *size != 0)
        {
            self.samples.resize(size as usize * FRAME_BYTES, 0);
            let (count, info) = self.capture.read_from_device(&mut self.samples)?;
            let length = u64::from(count) * TICKS_PER_SECOND / RATE;
            let start = if info.flags.timestamp_error || info.timestamp == 0 {
                now.saturating_sub(length)
            } else {
                info.timestamp
            };
            for span in clock
                .spans()
                .filter(|span| span.end > start && span.start < start + length)
            {
                let first = start.max(span.start);
                let end = (start + length).min(span.end);
                let output = (span.offset + first - span.start) * RATE / TICKS_PER_SECOND;
                let first_sample = ((first - start) * RATE).div_ceil(TICKS_PER_SECOND);
                let last_sample =
                    (((end - start) * RATE).div_ceil(TICKS_PER_SECOND)).min(u64::from(count));
                let skip = self.written.saturating_sub(output);
                if first_sample + skip < last_sample {
                    self.pad(output)?;
                    let range = (first_sample + skip) as usize * FRAME_BYTES
                        ..last_sample as usize * FRAME_BYTES;
                    self.output.write_all(&self.samples[range])?;
                    self.written += last_sample - first_sample - skip;
                }
            }
        }
        Ok(())
    }

    fn pad(&mut self, until: u64) -> Result<()> {
        let zeros = [0; 16_384];
        while self.written < until {
            let frames = (until - self.written).min((zeros.len() / FRAME_BYTES) as u64);
            self.output
                .write_all(&zeros[..frames as usize * FRAME_BYTES])?;
            self.written += frames;
        }
        Ok(())
    }
}

impl Drop for Track {
    fn drop(&mut self) {
        let _ = self.client.stop_stream();
    }
}

pub(super) struct Tracks {
    tracks: Vec<Track>,
    _com: Option<Com>,
}

impl Tracks {
    pub fn setup(folder: &Path, system: bool, mic: bool) -> Result<Self> {
        let com = (system || mic).then(Com::start).transpose()?;
        let mut tracks = Vec::new();
        if system {
            tracks.push(Track::new(folder, Direction::Render).context("无法打开默认系统声音输出")?);
        }
        if mic {
            tracks.push(
                Track::new(folder, Direction::Capture)
                    .context("无法打开默认麦克风，请检查设备和 Windows 麦克风权限")?,
            );
        }
        Ok(Self { tracks, _com: com })
    }

    pub fn start(&self) -> Result<()> {
        for track in &self.tracks {
            track.client.start_stream().context("录音设备启动失败")?;
        }
        Ok(())
    }

    pub fn is_enabled(&self) -> bool {
        !self.tracks.is_empty()
    }

    pub fn disable(&mut self) {
        self.tracks.clear();
    }

    pub fn drain(&mut self, clock: &Clock, now: u64) -> Result<()> {
        for track in &mut self.tracks {
            track.drain(clock, now)?;
        }
        Ok(())
    }

    pub fn mux(mut self, video: &Path, output: &Path, duration: f64) -> Result<()> {
        let mut ffmpeg = media::command("ffmpeg");
        ffmpeg
            .args(["-v", "error", "-nostdin", "-y", "-i"])
            .arg(video);
        for track in &mut self.tracks {
            track.pad((duration * RATE as f64).ceil() as u64)?;
            track.output.flush()?;
            ffmpeg
                .args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
                .arg(&track.path);
        }
        if self.tracks.len() == 2 {
            ffmpeg.args([
                "-filter_complex",
                "[1:a:0][2:a:0]amix=inputs=2:duration=longest[audio]",
                "-map",
                "[audio]",
            ]);
        } else {
            ffmpeg.args(["-map", "1:a:0"]);
        }
        ffmpeg
            .args([
                "-map",
                "0:v:0",
                "-c:v",
                "copy",
                "-c:a",
                "aac",
                "-b:a",
                "192k",
                "-t",
                &format!("{duration:.6}"),
                "-f",
                "mp4",
            ])
            .arg(output);
        media::run(&mut ffmpeg, "FFmpeg")?;
        Ok(())
    }
}
