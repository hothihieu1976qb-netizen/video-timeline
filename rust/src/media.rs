use anyhow::{Context, Result, bail, ensure};
use image::RgbImage;
use serde::Deserialize;
use std::{
    ffi::OsStr,
    io::{BufRead, BufReader, Read},
    path::{Path, PathBuf},
    process::{Child, ChildStdout, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Duration,
};

pub const SECOND: i64 = 1_000_000;

pub fn timestamp(t: i64) -> String {
    let t = t.max(0);
    let seconds = t / SECOND;
    format!(
        "{:02}:{:02}:{:02}.{:06}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60,
        t % SECOND
    )
}

fn seconds(t: i64) -> String {
    format!("{}.{:06}", t / SECOND, t % SECOND)
}

pub fn parse_time(text: &str) -> Result<i64> {
    let parts: Vec<_> = text.trim().split(':').collect();
    ensure!((1..=3).contains(&parts.len()), "请输入秒数或 HH:MM:SS.毫秒");
    let mut result = 0.0;
    for (i, part) in parts.iter().enumerate() {
        let v: f64 = part.parse().context("时间格式有误")?;
        ensure!(
            v.is_finite()
                && v >= 0.0
                && (i == 0 || v < 60.0)
                && (i + 1 == parts.len() || v.fract() == 0.0),
            "时间格式有误"
        );
        result = result * 60.0 + v;
    }
    ensure!(result < (i64::MAX / SECOND) as f64, "时间过长");
    Ok((result * SECOND as f64).round() as i64)
}

pub fn tool(name: &str) -> PathBuf {
    if let Some(path) = std::env::var_os(format!("VIDEO_TIMELINE_{}", name.to_uppercase())) {
        return path.into();
    }
    let filename = format!("{name}{}", std::env::consts::EXE_SUFFIX);
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let suite = if name == "ffprobe" { "ffmpeg" } else { name };
            for base in [
                dir.join("tools").join(suite),
                dir.join("tools"),
                dir.to_owned(),
            ] {
                let candidate = base.join(&filename);
                if candidate.is_file() {
                    return candidate;
                }
            }
        }
    }
    PathBuf::from(filename)
}

pub fn command(name: &str) -> Command {
    let mut cmd = Command::new(tool(name));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

pub fn run(cmd: &mut Command, name: &str) -> Result<Vec<u8>> {
    let result = cmd
        .output()
        .with_context(|| format!("无法启动 {name}。请检查应用 tools 目录或 PATH"))?;
    ensure!(
        result.status.success(),
        "{name} 运行失败：{}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(result.stdout)
}

#[derive(Clone, Debug)]
pub struct Media {
    pub path: PathBuf,
    pub stream: usize,
    pub width: u32,
    pub height: u32,
    pub origin: i64,
    pub duration: i64,
    pub rate: Option<f64>,
}

#[derive(Deserialize)]
struct Probe {
    streams: Vec<ProbeStream>,
    #[serde(default)]
    format: ProbeFormat,
}
#[derive(Default, Deserialize)]
struct ProbeFormat {
    start_time: Option<String>,
    duration: Option<String>,
}
#[derive(Deserialize)]
struct ProbeStream {
    index: usize,
    width: u32,
    height: u32,
    avg_frame_rate: Option<String>,
    duration: Option<String>,
    start_time: Option<String>,
    disposition: Option<Disposition>,
    #[serde(default)]
    side_data_list: Vec<SideData>,
}
#[derive(Deserialize)]
struct Disposition {
    attached_pic: Option<u8>,
}
#[derive(Deserialize)]
struct SideData {
    rotation: Option<i32>,
}

fn probe_time(value: Option<String>) -> Option<i64> {
    let seconds = value?.parse::<f64>().ok()?;
    seconds
        .is_finite()
        .then_some((seconds * SECOND as f64).round() as i64)
}

fn ratio(text: &str) -> Option<(i64, i64)> {
    let (a, b) = text.split_once('/')?;
    let a = a.parse::<i64>().ok()?;
    let b = b.parse::<i64>().ok()?;
    (b > 0).then_some((a, b))
}

pub fn probe(path: &Path) -> Result<Media> {
    let path = std::path::absolute(path)?;
    ensure!(path.is_file(), "请选择本地视频文件");
    let bytes = run(
        command("ffprobe")
            .args([
                "-v",
                "error",
                "-protocol_whitelist",
                "file,pipe",
                "-select_streams",
                "v",
                "-show_streams",
                "-show_format",
                "-of",
                "json",
            ])
            .arg(&path),
        "ffprobe",
    )?;
    let data: Probe = serde_json::from_slice(&bytes).context("无法读取视频元数据")?;
    let stream = data
        .streams
        .into_iter()
        .find(|stream| {
            stream.width > 0
                && stream.height > 0
                && stream.disposition.as_ref().and_then(|d| d.attached_pic) != Some(1)
        })
        .context("文件没有可读取的视频轨")?;
    let stream_start = probe_time(stream.start_time);
    let origin = probe_time(data.format.start_time)
        .or(stream_start)
        .unwrap_or(0);
    let duration = probe_time(stream.duration)
        .map(|duration| duration + stream_start.unwrap_or(origin) - origin)
        .or_else(|| probe_time(data.format.duration))
        .unwrap_or(0)
        .max(0);
    let rotation = stream
        .side_data_list
        .iter()
        .find_map(|item| item.rotation)
        .unwrap_or(0);
    let (width, height) = if rotation.rem_euclid(180) == 90 {
        (stream.height, stream.width)
    } else {
        (stream.width, stream.height)
    };
    let rate = stream
        .avg_frame_rate
        .as_deref()
        .and_then(ratio)
        .filter(|(a, _)| *a > 0)
        .map(|(a, b)| a as f64 / b as f64);
    Ok(Media {
        path,
        stream: stream.index,
        width,
        height,
        origin,
        duration,
        rate,
    })
}

pub fn fitted(media: &Media, max_width: u32, max_height: u32) -> (u32, u32) {
    let factor = (max_width as f64 / media.width as f64)
        .min(max_height as f64 / media.height as f64)
        .min(1.0);
    (
        (media.width as f64 * factor).round().max(1.0) as u32,
        (media.height as f64 * factor).round().max(1.0) as u32,
    )
}

#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub pts: i64,
    pub base: (i64, i64),
    pub time: i64,
    pub duration: i64,
}

fn to_us(value: i64, base: (i64, i64)) -> i64 {
    let numerator = value as i128 * base.0 as i128 * SECOND as i128;
    let denominator = base.1 as i128;
    ((numerator.abs() + denominator / 2) / denominator * numerator.signum()) as i64
}

fn value_after<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_once(key)?.1.split_whitespace().next()
}

fn read_stamp(line: &str, base: (i64, i64), origin: i64) -> Option<Stamp> {
    if !line.contains(" n:") {
        return None;
    }
    let pts = value_after(line, " pts:")?.parse::<i64>().ok()?;
    let duration = value_after(line, " duration:")
        .and_then(|d| d.parse().ok())
        .unwrap_or(0);
    Some(Stamp {
        pts,
        base,
        time: (to_us(pts, base) - origin).max(0),
        duration: to_us(duration, base),
    })
}

pub fn ffmpeg_input(media: &Media, start: i64) -> Command {
    let mut cmd = command("ffmpeg");
    cmd.args([
        "-hide_banner",
        "-nostdin",
        "-nostats",
        "-copyts",
        "-protocol_whitelist",
        "file,pipe",
    ]);
    if start > 0 {
        cmd.arg("-ss").arg(seconds(start));
    }
    cmd.args(["-threads", "4", "-i"])
        .arg(&media.path)
        .arg("-map")
        .arg(format!("0:{}", media.stream))
        .args(["-an", "-sn", "-dn"]);
    cmd
}

pub struct Decoder {
    child: Child,
    output: BufReader<ChildStdout>,
    stamps: mpsc::Receiver<Stamp>,
    error: Arc<Mutex<String>>,
    log: Option<std::thread::JoinHandle<()>>,
    size: (u32, u32),
}

impl Decoder {
    pub fn new(media: &Media, start: i64, size: (u32, u32)) -> Result<Self> {
        let mut child = ffmpeg_input(media, start)
            .args(["-filter_threads", "1", "-vf"])
            .arg(format!(
                "scale={}:{}:flags=fast_bilinear,format=rgb24,showinfo=checksum=0",
                size.0, size.1
            ))
            .args([
                "-threads:v",
                "1",
                "-fps_mode",
                "passthrough",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("无法启动 FFmpeg")?;
        let output = BufReader::new(child.stdout.take().expect("piped stdout"));
        let stderr = child.stderr.take().expect("piped stderr");
        let (tx, stamps) = mpsc::channel();
        let error = Arc::new(Mutex::new(String::new()));
        let errors = error.clone();
        let origin = media.origin;
        let log = std::thread::spawn(move || {
            let mut base = None;
            for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                if let Some(value) = value_after(&line, "config in time_base:") {
                    base = ratio(value.trim_end_matches(','));
                } else if let Some(base) = base {
                    if let Some(stamp) = read_stamp(&line, base, origin) {
                        if tx.send(stamp).is_err() {
                            return;
                        }
                        continue;
                    }
                }
                let mut errors = errors.lock().unwrap();
                if errors.len() > 6000 {
                    errors.clear();
                }
                errors.push_str(&line);
                errors.push('\n');
            }
        });
        Ok(Self {
            child,
            output,
            stamps,
            error,
            log: Some(log),
            size,
        })
    }

    pub fn read_into(&mut self, data: &mut Vec<u8>) -> Result<Option<Stamp>> {
        let size = self.size.0 as usize * self.size.1 as usize * 3;
        data.resize(size, 0);
        if self.output.read(&mut data[..1])? == 0 {
            let status = self.child.wait()?;
            if let Some(log) = self.log.take() {
                let _ = log.join();
            }
            ensure!(
                status.success(),
                "FFmpeg 预览失败：{}",
                self.error.lock().unwrap().trim()
            );
            return Ok(None);
        }
        self.output
            .read_exact(&mut data[1..])
            .context("视频帧未完整解码")?;
        let stamp = self
            .stamps
            .recv_timeout(Duration::from_secs(5))
            .context("未收到画面对应的显示时间戳")?;
        Ok(Some(stamp))
    }

    fn read_image(&mut self) -> Result<Option<Picture>> {
        let mut data = Vec::new();
        let Some(stamp) = self.read_into(&mut data)? else {
            return Ok(None);
        };
        let image =
            RgbImage::from_raw(self.size.0, self.size.1, data).context("视频画面尺寸无效")?;
        Ok(Some(Picture {
            stamp,
            image: Arc::new(image),
        }))
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(log) = self.log.take() {
            let _ = log.join();
        }
    }
}

#[derive(Clone)]
pub struct Picture {
    pub stamp: Stamp,
    pub image: Arc<RgbImage>,
}

pub struct Preview {
    current: Picture,
    next: Option<Picture>,
    decoder: Decoder,
}
impl Preview {
    pub fn open(media: &Media, target: i64, bounds: (u32, u32)) -> Result<Self> {
        let size = fitted(media, bounds.0, bounds.1);
        // Input seeking begins at a codec keyframe. A short preroll provides the frame
        // covering the requested position, including variable-rate inputs.
        let start = target.saturating_sub(SECOND).max(0);
        let mut decoder = Decoder::new(media, start, size)?;
        let mut first = decoder.read_image()?;
        if start > 0
            && first
                .as_ref()
                .is_none_or(|picture| picture.stamp.time > target)
        {
            decoder = Decoder::new(media, 0, size)?;
            first = decoder.read_image()?;
        }
        let current = first.context("视频在指定位置没有画面")?;
        let next = decoder.read_image()?;
        let mut preview = Self {
            current,
            next,
            decoder,
        };
        preview.at(target)?;
        Ok(preview)
    }

    pub fn at(&mut self, time: i64) -> Result<bool> {
        let mut changed = false;
        while self.next.as_ref().is_some_and(|p| p.stamp.time <= time) {
            self.current = self.next.take().unwrap();
            self.next = self.decoder.read_image()?;
            changed = true;
        }
        Ok(changed)
    }
    pub fn picture(&self) -> &Picture {
        &self.current
    }
    pub fn next_time(&self) -> Option<i64> {
        self.next.as_ref().map(|p| p.stamp.time)
    }
    pub fn end_time(&self) -> Option<i64> {
        self.next
            .is_none()
            .then_some(self.current.stamp.time + self.current.stamp.duration.max(1))
    }
}

pub fn select_inputs(
    cmd: &mut Command,
    folder: &Path,
    frames: &[usize],
    size: Option<(u32, u32)>,
    cancelled: &AtomicBool,
    progress: impl Fn(usize),
) -> Result<()> {
    ensure!(!frames.is_empty(), "选区中没有可导出的画面");
    let mut ranges = Vec::new();
    for &index in frames {
        if let Some((_, end)) = ranges.last_mut() {
            if *end + 1 == index {
                *end = index;
                continue;
            }
        }
        ranges.push((index, index));
    }
    fn expression(ranges: &[(usize, usize)]) -> String {
        if let [(first, last)] = ranges {
            if first == last {
                format!("eq(n,{first})")
            } else {
                format!("between(n,{first},{last})")
            }
        } else {
            let middle = ranges.len() / 2;
            format!(
                "if(lte(n,{}),{},{})",
                ranges[middle - 1].1,
                expression(&ranges[..middle]),
                expression(&ranges[middle..])
            )
        }
    }
    let mut filter = format!("select='{}'", expression(&ranges));
    if let Some((w, h)) = size {
        filter += &format!(",scale={w}:{h}:flags=bicubic");
    }
    let script = folder.join("selection.ffscript");
    std::fs::write(&script, filter)?;
    cmd.arg("-loglevel")
        .arg("error")
        .args(["-filter_threads", "2", "-/filter:v"])
        .arg(script)
        .args([
            "-fps_mode",
            "passthrough",
            "-pix_fmt",
            "rgb24",
            "-compression_level",
            "3",
            "-threads:v",
            "2",
        ]);
    cmd.arg("-frames:v").arg(frames.len().to_string());
    cmd.arg("-start_number").arg("0");
    cmd.arg(folder.join("%09d.png"));
    let error_path = folder.join("ffmpeg.log");
    let error_log = std::fs::File::create(&error_path)?;
    let mut child = cmd
        .stdout(Stdio::null())
        .stderr(error_log)
        .spawn()
        .context("无法启动 FFmpeg 导出")?;
    let mut count = 0;
    let mut last_report = std::time::Instant::now();
    loop {
        if cancelled.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("已取消");
        }
        let finished = child.try_wait()?;
        if let Some(status) = finished {
            ensure!(
                status.success(),
                "FFmpeg 导出失败：{}",
                std::fs::read_to_string(error_path).unwrap_or_default()
            );
        }
        if finished.is_some() || last_report.elapsed() >= Duration::from_millis(100) {
            let old_count = count;
            while count < frames.len() && read_frame_file(folder, count).is_file() {
                count += 1;
            }
            if count > old_count {
                progress(count);
            }
            last_report = std::time::Instant::now();
        }
        if finished.is_some() {
            ensure!(
                count == frames.len(),
                "FFmpeg 只提取到 {count} / {} 帧",
                frames.len()
            );
            break;
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    Ok(())
}

pub fn read_frame_file(folder: &Path, index: usize) -> PathBuf {
    folder.join(format!("{index:09}.png"))
}

pub fn language_args(path: &Path, langs: &str) -> Result<String> {
    let mut cmd = command("tesseract");
    if let Some(parent) = Path::new(&tool("tesseract")).parent() {
        let trained = parent.join("tessdata");
        if trained.is_dir() {
            cmd.arg("--tessdata-dir").arg(trained);
        }
    }
    let bytes = run(
        cmd.arg(path)
            .arg("stdout")
            .args(["-l", langs, "--psm", "11"])
            .env("OMP_THREAD_LIMIT", "1"),
        "Tesseract OCR",
    )?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_owned())
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or_else(|| OsStr::new("video"))
        .to_string_lossy()
        .into_owned()
}

pub fn source_name(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_else(|| OsStr::new("video"))
        .to_string_lossy()
        .into_owned()
}

pub fn verify_time(time: i64, media: &Media) -> Result<()> {
    if time < 0 || (media.duration > 0 && time > media.duration) {
        bail!("所选时刻超出了视频范围");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecodes_and_fractional_pts() {
        assert_eq!(parse_time("01:02:03.000004").unwrap(), 3_723_000_004);
        assert_eq!(timestamp(3_723_000_004), "01:02:03.000004");
        assert!(parse_time("00:60").is_err());
        assert!(parse_time("NaN").is_err());
        let line = "[Parsed_showinfo] n:   1 pts:  12012 pts_time:0.1334667 duration: 3003 duration_time:0.0333667";
        let stamp = read_stamp(line, (1, 90_000), 100_000).unwrap();
        assert_eq!(stamp.pts, 12_012);
        assert_eq!(stamp.time, 33_467);
        assert_eq!(stamp.duration, 33_367);
    }
}
