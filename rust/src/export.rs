use crate::media::{self, Decoder, Media, SECOND, Stamp};
use anyhow::{Context, Result, ensure};
use image::{Rgb, RgbImage, imageops};
use serde::Serialize;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

mod reuse;
pub use reuse::{Recipe, existing_output};

#[derive(Clone)]
pub struct Analysis {
    pub frames: Vec<Stamp>,
    pub cuts: Vec<usize>,
    pub end: i64,
    pub automatic_threshold: Option<f64>,
}

impl Analysis {
    pub fn frame_at(&self, time: i64) -> usize {
        self.frames
            .partition_point(|f| f.time <= time)
            .saturating_sub(1)
    }
}

pub fn scan(
    media: &Media,
    threshold: f64,
    cancelled: &AtomicBool,
    progress: impl Fn(i64),
) -> Result<Analysis> {
    ensure!(
        threshold > 0.0 && threshold <= 1.0,
        "切镜阈值须在 0 到 1 之间"
    );
    let mut decoder = Decoder::new(media, 0, (64, 48))?;
    let mut frames: Vec<Stamp> = Vec::new();
    let mut cuts = Vec::new();
    let mut previous: Vec<u8> = Vec::new();
    let mut current = Vec::new();
    while let Some(stamp) = decoder.read_into(&mut current)? {
        ensure!(!cancelled.load(Ordering::Relaxed), "已取消");
        if let Some(last) = frames.last() {
            ensure!(stamp.time >= last.time, "原片时间戳顺序异常");
            let score = previous
                .iter()
                .zip(&current)
                .map(|(&left, &right)| left.abs_diff(right) as u64)
                .sum::<u64>();
            if score as f64 >= threshold * (current.len() * 255) as f64 {
                cuts.push(frames.len());
            }
        }
        if frames.len() % 20 == 0 {
            progress(stamp.time);
        }
        frames.push(stamp);
        std::mem::swap(&mut previous, &mut current);
    }
    let last = frames.last().copied().context("视频里没有可解码画面")?;
    let last_gap = frames
        .len()
        .checked_sub(2)
        .map_or(0, |i| last.time - frames[i].time);
    let end = last.time
        + last
            .duration
            .max(if last.duration > 0 { 0 } else { last_gap });
    Ok(Analysis {
        frames,
        cuts,
        end: end.max(last.time + 1),
        automatic_threshold: Some(threshold),
    })
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Shots,
    All,
    Single,
}
impl Mode {
    fn label(self) -> &'static str {
        match self {
            Self::Shots => "shots",
            Self::All => "all",
            Self::Single => "single",
        }
    }
}

#[derive(Clone, PartialEq, Serialize)]
pub struct Options {
    pub sheets: bool,
    pub pngs: bool,
    pub mode: Mode,
    pub start: i64,
    pub end: Option<i64>,
    pub fps: f64,
    pub threshold: f64,
    pub ocr: Option<String>,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            sheets: true,
            pngs: true,
            mode: Mode::Shots,
            start: 0,
            end: None,
            fps: 0.5,
            threshold: 0.26,
            ocr: None,
        }
    }
}

impl Options {
    fn interval(&self) -> i64 {
        (SECOND as f64 / self.fps).round() as i64
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(self.sheets || self.pngs, "请勾选至少一种输出");
        ensure!(
            self.start >= 0 && self.end.is_none_or(|end| end > self.start),
            "结束时间须晚于开始"
        );
        ensure!(
            self.fps.is_finite() && self.fps > 0.0 && self.interval() > 0,
            "采样帧率无效"
        );
        ensure!(
            self.threshold > 0.0 && self.threshold <= 1.0,
            "切镜阈值须在 0 到 1 之间"
        );
        Ok(())
    }
}

#[derive(Serialize)]
struct Frame {
    shot: Option<usize>,
    frame: usize,
    time_us: i64,
    timecode: String,
    source_pts: i64,
    source_time_base: String,
    resolution: [u32; 2],
    roles: Vec<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    image: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sheet: Option<SheetCell>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ocr_text: Option<String>,
}

#[derive(Serialize)]
struct SheetCell {
    path: String,
    row: usize,
    column: usize,
}

#[derive(Serialize)]
struct Shot {
    shot: usize,
    start_us: i64,
    end_us: i64,
    start_timecode: String,
    end_timecode: String,
    start_boundary: &'static str,
    end_boundary: &'static str,
    first_frame: usize,
    last_frame: usize,
    frames: Vec<usize>,
}

fn select(
    media: &Media,
    analysis: &Analysis,
    options: &Options,
) -> Result<(Vec<Frame>, Vec<Shot>)> {
    let frames = &analysis.frames;
    let record = |i: usize, shot, roles| {
        let stamp = frames[i];
        Frame {
            shot,
            frame: i + 1,
            time_us: stamp.time,
            timecode: media::timestamp(stamp.time),
            source_pts: stamp.pts,
            source_time_base: format!("{}/{}", stamp.base.0, stamp.base.1),
            resolution: [media.width, media.height],
            roles,
            image: None,
            sheet: None,
            ocr_text: None,
        }
    };
    if options.mode == Mode::Single {
        ensure!(options.start <= analysis.end, "所选时间超过视频画面范围");
        return Ok((
            vec![record(
                analysis.frame_at(options.start),
                None,
                vec!["requested"],
            )],
            Vec::new(),
        ));
    }
    let start = frames.partition_point(|f| f.time < options.start);
    let end = frames.partition_point(|f| f.time < options.end.unwrap_or(i64::MAX));
    ensure!(end > start, "选区内没有画面");
    let boundaries = std::iter::once(start)
        .chain(
            analysis
                .cuts
                .iter()
                .copied()
                .filter(|cut| *cut > start && *cut < end),
        )
        .chain(std::iter::once(end))
        .collect::<Vec<_>>();
    let mut selected = Vec::new();
    let mut shots = Vec::new();
    for (id, span) in boundaries.windows(2).enumerate() {
        let first = span[0];
        let stop = span[1];
        let last = stop - 1;
        let shot = id + 1;
        let mut next_sample = frames[first].time.saturating_add(options.interval());
        let mut frame_numbers = Vec::new();
        for (i, stamp) in frames.iter().enumerate().take(stop).skip(first) {
            let mut roles = Vec::new();
            if i == first {
                roles.push("first");
            }
            if i == last {
                roles.push("last");
            }
            if i != first && i != last && (options.mode == Mode::All || stamp.time >= next_sample) {
                roles.push("sample");
                if options.mode == Mode::Shots {
                    let index = (stamp.time - frames[first].time) / options.interval() + 1;
                    next_sample = frames[first]
                        .time
                        .saturating_add(index.saturating_mul(options.interval()));
                }
            }
            if !roles.is_empty() {
                selected.push(record(i, Some(shot), roles));
                frame_numbers.push(i + 1);
            }
        }
        let left = frames[first].time;
        let right = if stop < end {
            frames[stop].time
        } else {
            options.end.unwrap_or(analysis.end).min(analysis.end)
        };
        shots.push(Shot {
            shot,
            start_us: left,
            end_us: right,
            start_timecode: media::timestamp(left),
            end_timecode: media::timestamp(right),
            start_boundary: if first == 0 {
                "video_start"
            } else if first == start {
                "range"
            } else {
                "cut"
            },
            end_boundary: if stop < end {
                "cut"
            } else if right < analysis.end {
                "range"
            } else {
                "video_end"
            },
            first_frame: first + 1,
            last_frame: last + 1,
            frames: frame_numbers,
        });
    }
    Ok((selected, shots))
}

// Labels are drawn with a small high-contrast pixel font. Only frame IDs and timecodes use it.
fn label(image: &mut RgbImage, text: &str, x: u32, y: u32) {
    for (j, char) in text.bytes().enumerate() {
        let rows: [u8; 5] = match char {
            b'0' => [7, 5, 5, 5, 7],
            b'1' => [2, 6, 2, 2, 7],
            b'2' => [7, 1, 7, 4, 7],
            b'3' => [7, 1, 7, 1, 7],
            b'4' => [5, 5, 7, 1, 1],
            b'5' => [7, 4, 7, 1, 7],
            b'6' => [7, 4, 7, 5, 7],
            b'7' => [7, 1, 1, 1, 1],
            b'8' => [7, 5, 7, 5, 7],
            b'9' => [7, 5, 7, 1, 7],
            b':' => [0, 2, 0, 2, 0],
            b'.' => [0, 0, 0, 0, 2],
            b'F' => [7, 4, 7, 4, 4],
            b'S' => [7, 4, 7, 1, 7],
            _ => [0; 5],
        };
        for (row, line) in rows.iter().enumerate() {
            for col in 0..3 {
                if line & (1 << (2 - col)) == 0 {
                    continue;
                }
                for dy in 0..2 {
                    for dx in 0..2 {
                        let p = (x + j as u32 * 8 + col * 2 + dx, y + row as u32 * 2 + dy);
                        if p.0 < image.width() && p.1 < image.height() {
                            image.put_pixel(p.0, p.1, Rgb([233, 243, 249]));
                        }
                    }
                }
            }
        }
    }
}

struct Sheets {
    pages: Vec<String>,
    page: RgbImage,
    used: usize,
}
impl Sheets {
    const W: u32 = 320;
    const H: u32 = 213;
    const PER_PAGE: usize = 16;
    fn new() -> Self {
        Self {
            pages: Vec::new(),
            page: RgbImage::from_pixel(Self::W * 4, Self::H * 4, Rgb([17, 25, 36])),
            used: 0,
        }
    }
    fn add(&mut self, root: &Path, frame: &mut Frame, source: &Path) -> Result<()> {
        if self.used == 0 {
            self.pages
                .push(format!("sheets/sheet_{:04}.jpg", self.pages.len() + 1));
        }
        let row = self.used / 4;
        let col = self.used % 4;
        let x = col as u32 * Self::W;
        let y = row as u32 * Self::H;
        let thumb = image::open(source)?
            .thumbnail(Self::W - 10, Self::H - 30)
            .to_rgb8();
        imageops::replace(
            &mut self.page,
            &thumb,
            (x + (Self::W - thumb.width()) / 2).into(),
            (y + 5).into(),
        );
        let heading = frame.shot.map_or(String::new(), |s| format!("S{s:03}  "));
        label(
            &mut self.page,
            &format!("{heading}F{:06}  {}", frame.frame, frame.timecode),
            x + 8,
            y + Self::H - 18,
        );
        frame.sheet = Some(SheetCell {
            path: self.pages.last().unwrap().clone(),
            row: row + 1,
            column: col + 1,
        });
        self.used += 1;
        if self.used == Self::PER_PAGE {
            self.flush(root)?;
        }
        Ok(())
    }
    fn flush(&mut self, root: &Path) -> Result<()> {
        if self.used == 0 {
            return Ok(());
        }
        let height = self.used.div_ceil(4) as u32 * Self::H;
        let cropped = imageops::crop_imm(&self.page, 0, 0, self.page.width(), height).to_image();
        cropped.save(root.join(self.pages.last().unwrap()))?;
        self.page.pixels_mut().for_each(|p| *p = Rgb([17, 25, 36]));
        self.used = 0;
        Ok(())
    }
}

pub fn unique_output(source: &Media, parent: &Path, suffix: &str) -> PathBuf {
    let name = format!("{}_{suffix}", media::source_name(&source.path));
    let mut output = parent.join(&name);
    let mut index = 2;
    while output.exists() {
        output = parent.join(format!("{name}_{index}"));
        index += 1;
    }
    output
}

pub fn export(
    media: &Media,
    output: &Path,
    options: &Options,
    analysis: Option<&Analysis>,
    cancelled: &AtomicBool,
    progress: impl Fn(String),
) -> Result<usize> {
    options.validate()?;
    ensure!(!output.exists(), "输出目录已存在");
    let request = Recipe::new(options, analysis).stamp(media);
    let owned;
    let analysis = if let Some(existing) = analysis {
        existing
    } else {
        progress("正在分析镜头".into());
        owned = scan(media, options.threshold, cancelled, |time| {
            progress(format!("正在分析 · {}", media::timestamp(time)))
        })?;
        &owned
    };
    let (mut frames, shots) = select(media, analysis, options)?;
    let parent = output.parent().context("输出路径无效")?;
    fs::create_dir_all(parent)?;
    let temp = tempfile::Builder::new()
        .prefix(".video-timeline-")
        .tempdir_in(parent)?;
    let root = temp.path().join("export");
    fs::create_dir(&root)?;
    let decoded = temp.path().join("decoded");
    fs::create_dir(&decoded)?;
    if options.pngs {
        fs::create_dir(root.join("frames"))?;
    }
    if options.sheets {
        fs::create_dir(root.join("sheets"))?;
    }
    progress(format!("正在导出 {} 张源画面", frames.len()));
    let selected = frames.iter().map(|f| f.frame - 1).collect::<Vec<_>>();
    let size = (!options.pngs && options.ocr.is_none()).then(|| media::fitted(media, 480, 300));
    if options.mode == Mode::Single {
        let picture = media::Preview::open(
            media,
            frames[0].time_us,
            size.unwrap_or((media.width, media.height)),
        )?;
        ensure!(
            picture.picture().stamp.time == frames[0].time_us,
            "截图时刻和原片帧索引不一致"
        );
        picture
            .picture()
            .image
            .save(media::read_frame_file(&decoded, 0))?;
    } else {
        media::select_inputs(
            &mut media::ffmpeg_input(media, 0),
            &decoded,
            &selected,
            size,
            cancelled,
        )?;
    }
    let mut sheets = Sheets::new();
    let mut text_index = String::from("# 画面文字识别\n\n每项对应原片中的一张已导出画面。\n");
    let frame_count = frames.len();
    for (i, frame) in frames.iter_mut().enumerate() {
        ensure!(!cancelled.load(Ordering::Relaxed), "已取消");
        let file = media::read_frame_file(&decoded, i);
        if options.sheets {
            sheets.add(&root, frame, &file)?;
        }
        if let Some(langs) = &options.ocr {
            progress(format!("正在本地识别画面文字 · {} / {frame_count}", i + 1));
            let text = media::language_args(&file, langs)?;
            if !text.is_empty() {
                text_index.push_str(&format!(
                    "\n## {} · 第 {} 帧\n\n{}\n",
                    frame.timecode, frame.frame, text
                ));
                frame.ocr_text = Some(text);
            }
        }
        if options.pngs {
            let path = format!(
                "frames/frame_{:06}_{}.png",
                frame.frame,
                frame.timecode.replace(':', "-")
            );
            fs::rename(&file, root.join(&path))?;
            frame.image = Some(path);
        }
    }
    sheets.flush(&root)?;
    let json = serde_json::json!({
        "schema_version": 1,
        "source": {"filename": media::file_name(&media.path), "container_time_origin_us": media.origin,
                   "video_stream_index": media.stream, "estimated_video_end_us": analysis.end},
        "selection": {"mode": options.mode.label(), "frame_count": frame_count, "requested_start_us": options.start,
                      "requested_end_us": options.end, "sample_interval_us": options.interval(), "ocr_languages": options.ocr},
        "export_request": request,
        "sheets": sheets.pages, "shots": shots, "frames": frames,
    });
    fs::write(
        root.join("timeline.json"),
        serde_json::to_vec_pretty(&json)?,
    )?;
    let mut guide = format!(
        "# 视频时间轴\n\n本次导出 {frame_count} 张画面，{} 个镜头区间。\n\n\
        打开 timeline.json 后，按 shots 定位镜头，再从 frames 载入拼图或 PNG。按 timecode 引用原片时间。\
        镜头结束时间是区间右边界，last_frame 是实际尾帧。时间轴只涵盖画面。\n\n",
        shots.len()
    );
    if options.ocr.is_some() {
        fs::write(root.join("OCR.md"), text_index)?;
        guide.push_str("画面识别结果见 [OCR.md](OCR.md) 与 frames[].ocr_text。\n\n");
    }
    for page in &sheets.pages {
        guide.push_str(&format!("- [{page}]({page})\n"));
    }
    fs::write(root.join("READ_FOR_CODEX.md"), guide)?;
    ensure!(
        !cancelled.load(Ordering::Relaxed) && !output.exists(),
        "导出已取消或输出目录被占用"
    );
    fs::rename(&root, output)?;
    Ok(frame_count)
}

pub fn comparison(
    a: (&Media, &media::Picture),
    b: (&Media, &media::Picture),
    offset: i64,
    parent: &Path,
    note: &str,
    ocr: Option<&str>,
) -> Result<PathBuf> {
    let output = unique_output(a.0, parent, "对照");
    fs::create_dir_all(parent)?;
    let temp = tempfile::Builder::new()
        .prefix(".video-comparison-")
        .tempdir_in(parent)?;
    let root = temp.path().join("comparison");
    fs::create_dir(&root)?;
    let mut record = Vec::new();
    for (key, (media, picture)) in [("A", a), ("B", b)] {
        let path = format!(
            "{key}_{}.png",
            media::timestamp(picture.stamp.time).replace(':', "-")
        );
        // Re-decode the matching frame at source resolution for the saved comparison.
        let preview = media::Preview::open(media, picture.stamp.time, (media.width, media.height))?;
        preview.picture().image.save(root.join(&path))?;
        let text = ocr
            .map(|lang| media::language_args(&root.join(&path), lang))
            .transpose()?;
        record.push(serde_json::json!({
            "label":key, "source":media::file_name(&media.path), "image":path, "time_us":picture.stamp.time,
            "timecode": media::timestamp(picture.stamp.time), "ocr_text":text,
        }));
    }
    fs::write(
        root.join("comparison.json"),
        serde_json::to_vec_pretty(&serde_json::json!({
            "offset_b_minus_a_us":offset, "frames":record, "note":note,
        }))?,
    )?;
    fs::write(
        root.join("READ_FOR_CODEX.md"),
        "# 视频 A/B 对照\n\n\
        读取 comparison.json 与同目录的两张 PNG。按两边各自的原片 timecode 引用证据。\n",
    )?;
    fs::rename(&root, &output)?;
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (Media, Analysis) {
        let media = Media {
            path: PathBuf::from("original.mkv"),
            duration: 640_000,
            origin: 0,
            stream: 0,
            width: 320,
            height: 180,
            rate: Some(25.0),
        };
        let frames = [0, 40, 100, 180, 400, 445, 600]
            .into_iter()
            .map(|pts| Stamp {
                pts,
                base: (1, 1000),
                time: pts * 1000,
                duration: 40_000,
            })
            .collect();
        (
            media,
            Analysis {
                frames,
                cuts: vec![3, 6],
                end: 640_000,
                automatic_threshold: Some(Options::default().threshold),
            },
        )
    }

    #[test]
    fn uses_edited_cuts_and_preserves_actual_tail_frames() {
        let (media, mut analysis) = fixture();
        analysis.cuts = vec![4];
        let (selected, shots) = select(&media, &analysis, &Options::default()).unwrap();
        assert_eq!(shots.len(), 2);
        assert_eq!((shots[0].end_us, shots[0].last_frame), (400_000, 4));
        assert_eq!((shots[1].start_us, shots[1].first_frame), (400_000, 5));
        assert_eq!(
            selected
                .iter()
                .map(|f| (f.frame, f.time_us))
                .collect::<Vec<_>>(),
            [(1, 0), (4, 180_000), (5, 400_000), (7, 600_000)],
        );
    }

    #[test]
    fn selects_displayed_frame_at_in_between_time() {
        let (media, analysis) = fixture();
        let options = Options {
            mode: Mode::Single,
            start: 424_000,
            ..Options::default()
        };
        let (frames, shots) = select(&media, &analysis, &options).unwrap();
        assert!(shots.is_empty());
        assert_eq!((frames[0].frame, frames[0].time_us), (5, 400_000));
    }

    #[test]
    fn reuses_matching_complete_timeline_and_checks_older_exports() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let parent = directory.path();
        let (mut media, mut analysis) = fixture();
        media.path = parent.join("录屏.mp4");
        fs::write(&media.path, b"source")?;
        let path = unique_output(&media, parent, "时间轴");
        fs::create_dir_all(path.join("frames"))?;
        fs::write(path.join("READ_FOR_CODEX.md"), b"ready")?;
        let options = Options {
            sheets: false,
            ..Options::default()
        };
        let recipe = Recipe::new(&options, None);
        let (mut frames, shots) = select(&media, &analysis, &options)?;
        for frame in &mut frames {
            let name = format!("frames/{}.png", frame.frame);
            fs::write(path.join(&name), b"png")?;
            frame.image = Some(name);
        }
        let mut json = serde_json::json!({
            "schema_version": 1,
            "source": {"filename": media::file_name(&media.path), "container_time_origin_us": media.origin,
                "video_stream_index": media.stream, "estimated_video_end_us": analysis.end},
            "selection": {"mode": "shots", "frame_count": frames.len(), "requested_start_us": 0,
                "requested_end_us": null, "sample_interval_us": options.interval(), "ocr_languages": null},
            "sheets": [], "shots": shots, "frames": frames,
        });
        let index = path.join("timeline.json");
        fs::write(&index, serde_json::to_vec(&json)?)?;
        assert_eq!(
            existing_output(&media, parent, &recipe, Some(&analysis)),
            Some(path.clone())
        );

        json["export_request"] = recipe.stamp(&media).context("source timestamp missing")?;
        fs::write(&index, serde_json::to_vec(&json)?)?;
        assert_eq!(
            existing_output(&media, parent, &recipe, None),
            Some(path.clone())
        );
        let altered = Recipe::new(
            &Options {
                fps: 2.0,
                ..options.clone()
            },
            None,
        );
        assert!(existing_output(&media, parent, &altered, None).is_none());
        analysis.cuts = vec![4];
        analysis.automatic_threshold = None;
        let edited = Recipe::new(&options, Some(&analysis));
        assert!(existing_output(&media, parent, &edited, Some(&analysis)).is_none());
        fs::remove_file(path.join(frames[0].image.as_ref().unwrap()))?;
        assert!(existing_output(&media, parent, &recipe, None).is_none());
        Ok(())
    }
}
