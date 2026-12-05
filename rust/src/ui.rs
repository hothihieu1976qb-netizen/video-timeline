use crate::{
    export::{self, Analysis, Mode, Options},
    media::{self, Media, Picture, Preview},
};
use anyhow::{Context, Result, ensure};
use eframe::egui;

#[cfg(windows)]
mod recorder;
mod workbench;
use std::{
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
use workbench::{InspectorPage, install_theme};

#[derive(Clone)]
struct View {
    frame: Picture,
    next: Option<i64>,
}
fn view(preview: &Preview) -> View {
    View {
        frame: preview.picture().clone(),
        next: preview.next_time(),
    }
}

enum Job {
    Open(usize, Media),
    #[cfg(windows)]
    OpenRecording(Media, Option<Options>, Option<String>),
    #[cfg(windows)]
    RecordingSaveFailed(crate::recording::Draft, Option<Options>, String),
    Analysis(Analysis),
    CutPair(View, View, i64),
    Timeline(Timeline, Option<Arc<Analysis>>, bool),
    Comparison(PathBuf),
    Ocr(String, i64),
}
enum Message {
    Done(Result<Job>),
    PlaybackDone(u64),
    Status(String),
    ExportProgress(export::Progress),
}

struct Timeline {
    path: PathBuf,
    recipe: export::Recipe,
}

type VisualResult = Result<Box<[Option<View>; 2]>>;
type LatestVisual = Arc<Mutex<Option<(u64, VisualResult)>>>;

fn publish_visual(slot: &LatestVisual, generation: u64, result: VisualResult) {
    let mut slot = slot.lock().unwrap();
    if slot
        .as_ref()
        .is_none_or(|(queued, _)| *queued <= generation)
    {
        *slot = Some((generation, result));
    }
}

pub struct App {
    ctx: egui::Context,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
    latest_visual: LatestVisual,
    media: [Option<Media>; 2],
    views: [Option<View>; 2],
    textures: [Option<egui::TextureHandle>; 2],
    next_initial: Option<PathBuf>,
    initialized: bool,
    compare: bool,
    inspector: InspectorPage,
    cut_view: bool,
    cursor: i64,
    seek_drag: Option<i64>,
    generation: u64,
    visual_pending: bool,
    playing: bool,
    play_cancel: Arc<AtomicBool>,
    job_cancel: Arc<AtomicBool>,
    busy: bool,
    status: String,
    error: bool,
    export_fraction: Option<f32>,
    analysis: Option<Arc<Analysis>>,
    selected_cut: Option<usize>,
    options: Options,
    start_text: String,
    end_text: String,
    goto_text: String,
    sync_a: String,
    sync_b: String,
    offset: i64,
    ocr_enabled: bool,
    lang: String,
    ocr_text: String,
    export_dir: Option<PathBuf>,
    latest: Option<PathBuf>,
    timeline: Option<Timeline>,
    note: String,
    #[cfg(windows)]
    recorder: recorder::Panel,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, path: Option<PathBuf>) -> Self {
        let ctx = cc.egui_ctx.clone();
        let mut fonts = egui::FontDefinitions::default();
        let candidates = [
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
            PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
            PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
        ];
        let fallback = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|p| p.join("tools/NotoSansSC.ttf")));
        if let Some(bytes) = fallback
            .into_iter()
            .chain(candidates)
            .find_map(|path| std::fs::read(path).ok())
        {
            fonts.font_data.insert(
                "cjk".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
                fonts
                    .families
                    .entry(family)
                    .or_default()
                    .push("cjk".to_owned());
            }
        }
        ctx.set_fonts(fonts);
        install_theme(&ctx);
        let (tx, rx) = mpsc::channel();
        Self {
            ctx,
            tx,
            rx,
            latest_visual: Arc::default(),
            media: [None, None],
            views: [None, None],
            textures: [None, None],
            next_initial: path,
            initialized: false,
            compare: false,
            inspector: InspectorPage::Shots,
            cut_view: false,
            cursor: 0,
            seek_drag: None,
            generation: 0,
            visual_pending: false,
            playing: false,
            play_cancel: Arc::new(AtomicBool::new(false)),
            job_cancel: Arc::new(AtomicBool::new(false)),
            busy: false,
            status: "拖入视频开始".into(),
            error: false,
            export_fraction: None,
            analysis: None,
            selected_cut: None,
            options: Options::default(),
            start_text: "0".into(),
            end_text: String::new(),
            goto_text: String::new(),
            sync_a: "0".into(),
            sync_b: "0".into(),
            offset: 0,
            ocr_enabled: false,
            lang: "chi_sim+eng".into(),
            ocr_text: String::new(),
            export_dir: None,
            latest: None,
            timeline: None,
            note: String::new(),
            #[cfg(windows)]
            recorder: recorder::Panel::default(),
        }
    }

    fn report(&mut self, text: impl Into<String>, error: bool) {
        self.status = text.into();
        self.error = error;
    }

    fn job(
        &mut self,
        text: &str,
        action: impl FnOnce(mpsc::Sender<Message>, Arc<AtomicBool>, egui::Context) -> Result<Job>
        + Send
        + 'static,
    ) {
        self.busy = true;
        self.export_fraction = None;
        self.report(text, false);
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        self.job_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.job_cancel.clone();
        std::thread::spawn(move || {
            let result = action(tx.clone(), cancel, ctx.clone());
            let _ = tx.send(Message::Done(result));
            ctx.request_repaint();
        });
    }

    fn stop(&mut self) {
        self.play_cancel.store(true, Ordering::Relaxed);
        self.generation += 1;
        self.playing = false;
        self.visual_pending = false;
    }

    fn load(&mut self, index: usize, path: PathBuf) {
        if self.busy {
            return;
        }
        self.stop();
        self.job("正在打开视频", move |_, _, _| {
            Ok(Job::Open(index, media::probe(&path)?))
        });
    }

    fn choose(&mut self, index: usize) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("视频", &["mp4", "mov", "mkv", "webm", "avi", "m4v", "mts"])
            .pick_file()
        {
            self.load(index, path);
        }
    }

    fn position(&self) -> i64 {
        self.views[0]
            .as_ref()
            .map_or(self.cursor, |v| v.frame.stamp.time)
    }

    fn duration(&self) -> i64 {
        let Some(a) = &self.media[0] else { return 0 };
        self.analysis
            .as_ref()
            .map_or(a.duration, |a| a.end)
            .max(self.position())
    }

    fn pair_media(&self) -> [Option<Media>; 2] {
        [
            self.media[0].clone(),
            if self.compare {
                self.media[1].clone()
            } else {
                None
            },
        ]
    }

    fn seek(&mut self, time: i64) {
        if self.media[0].is_none() {
            return;
        }
        if self.cut_view && !self.busy {
            self.report("已返回播放预览", false);
        }
        self.stop();
        self.cut_view = false;
        self.cursor = time.clamp(0, self.duration().max(time));
        let (generation, time, offset, inputs) =
            (self.generation, self.cursor, self.offset, self.pair_media());
        let ctx = self.ctx.clone();
        let latest = self.latest_visual.clone();
        self.visual_pending = true;
        std::thread::spawn(move || {
            let result = preview_at(inputs, time, offset);
            publish_visual(&latest, generation, result.map(Box::new));
            ctx.request_repaint();
        });
    }

    fn play(&mut self) {
        if self.playing {
            self.stop();
            if !self.busy {
                self.report("播放已暂停", false);
            }
            return;
        }
        if self.media[0].is_none() || self.visual_pending {
            return;
        }
        let inputs = self.pair_media();
        let limit = self.duration();
        let (start, end) = if let Some(b) = &inputs[1] {
            (
                0.max(-self.offset),
                limit.min(b.duration.saturating_sub(self.offset)),
            )
        } else {
            (0, limit)
        };
        if inputs[1].is_some() && end <= start {
            self.report("A/B 同步点没有重叠播放区间", true);
            return;
        }
        let position = self.position();
        let at_last_frame = self.views[0].as_ref().is_some_and(|v| v.next.is_none());
        let begin = if at_last_frame
            || position < start
            || (end > 0 && position >= end.saturating_sub(15_000))
        {
            start
        } else {
            position
        };
        self.stop();
        self.playing = true;
        self.cut_view = false;
        self.play_cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.play_cancel.clone();
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        let latest = self.latest_visual.clone();
        let (generation, offset) = (self.generation, self.offset);
        std::thread::spawn(move || {
            let send = |data| {
                publish_visual(&latest, generation, data);
                ctx.request_repaint();
            };
            if let Err(error) = play_pair(inputs, begin, end, offset, &cancel, &send) {
                send(Err(error));
            }
            let _ = tx.send(Message::PlaybackDone(generation));
            ctx.request_repaint();
        });
    }

    fn set_view(&mut self, i: usize, value: Option<View>) {
        if let Some(v) = &value {
            let image = &v.frame.image;
            if !self.views[i]
                .as_ref()
                .is_some_and(|prior| Arc::ptr_eq(&prior.frame.image, image))
            {
                let image = egui::ColorImage::from_rgb(
                    [image.width() as usize, image.height() as usize],
                    image.as_raw(),
                );
                if let Some(texture) = &mut self.textures[i] {
                    texture.set(image, egui::TextureOptions::LINEAR);
                } else {
                    self.textures[i] = Some(self.ctx.load_texture(
                        format!("video-{i}"),
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                }
            }
        } else {
            self.textures[i] = None;
        }
        self.views[i] = value;
    }

    fn poll(&mut self) {
        while let Ok(message) = self.rx.try_recv() {
            match message {
                Message::Status(text) => self.report(text, false),
                Message::ExportProgress(progress) => {
                    self.export_fraction = progress.fraction();
                    self.report(progress.status(), false);
                }
                Message::PlaybackDone(generation) if generation == self.generation => {
                    self.playing = false
                }
                Message::Done(result) => {
                    self.busy = false;
                    self.export_fraction = None;
                    match result {
                        Ok(Job::Open(i, source)) => {
                            self.apply_open(i, source);
                            self.report("视频已打开", false);
                        }
                        #[cfg(windows)]
                        Ok(Job::OpenRecording(source, options, notice)) => {
                            self.compare = false;
                            self.inspector = InspectorPage::Export;
                            self.apply_open(0, source.clone());
                            self.start_text = "0".into();
                            self.end_text.clear();
                            self.report(notice.unwrap_or_else(|| "录屏已保存并打开".into()), false);
                            if let Some(options) = options {
                                self.ocr_enabled = options.ocr.is_some();
                                self.options = options.clone();
                                self.start_export(source, options, false);
                            }
                        }
                        #[cfg(windows)]
                        Ok(Job::RecordingSaveFailed(draft, options, error)) => {
                            self.recorder.save_failed(draft, options, error);
                        }
                        Ok(Job::Analysis(analysis)) => {
                            self.report(
                                format!("找到 {} 个切点，可在时间轴上调整", analysis.cuts.len()),
                                false,
                            );
                            self.analysis = Some(Arc::new(analysis));
                            self.selected_cut = None;
                        }
                        Ok(Job::CutPair(before, after, time)) => {
                            self.cut_view = true;
                            self.cursor = time;
                            self.set_view(0, Some(before));
                            self.set_view(1, Some(after));
                            self.report("正在对照相邻镜头首尾帧", false);
                        }
                        Ok(Job::Timeline(timeline, analysis, open_existing)) => {
                            if let Some(analysis) = analysis {
                                self.analysis = Some(analysis);
                            }
                            let path = timeline.path.clone();
                            self.report(
                                format!("时间轴已保存 · {}", media::file_name(&path)),
                                false,
                            );
                            if open_existing && let Err(error) = open::that(&path) {
                                self.report(format!("时间轴已保存，无法打开目录：{error}"), true);
                            }
                            self.latest = Some(path);
                            self.timeline = Some(timeline);
                        }
                        Ok(Job::Comparison(path)) => {
                            self.report(format!("已导出 {}", media::file_name(&path)), false);
                            self.latest = Some(path);
                        }
                        Ok(Job::Ocr(text, time)) => {
                            self.ocr_text = if text.is_empty() {
                                "此帧未识别到文本".into()
                            } else {
                                text
                            };
                            self.report(format!("识别完成 · {}", media::timestamp(time)), false);
                        }
                        Err(error) => self.report(format!("{error:#}"), true),
                    }
                }
                _ => {}
            }
        }
        let latest = self.latest_visual.lock().unwrap().take();
        if let Some((_, result)) = latest.filter(|(generation, _)| *generation == self.generation) {
            self.visual_pending = false;
            match result {
                Ok(pair) => {
                    let [a, b] = *pair;
                    self.set_view(0, a);
                    self.set_view(1, b);
                }
                Err(error) => {
                    self.playing = false;
                    self.report(format!("{error:#}"), true);
                }
            }
        }
    }

    fn apply_open(&mut self, index: usize, source: Media) {
        self.media[index] = Some(source);
        self.cut_view = false;
        if index == 0 {
            self.analysis = None;
            self.selected_cut = None;
            self.export_dir = None;
            self.latest = None;
            self.timeline = None;
            self.ocr_text.clear();
            self.set_view(0, None);
        } else {
            self.compare = true;
        }
        self.seek(if index == 0 { 0 } else { self.position() });
    }

    fn detect_cuts(&mut self) {
        let Some(source) = self.media[0].clone() else {
            return;
        };
        let threshold = self.options.threshold;
        self.job("正在检测切点", move |tx, cancel, ctx| {
            Ok(Job::Analysis(export::scan(
                &source,
                threshold,
                &cancel,
                |time| {
                    let _ = tx.send(Message::Status(format!(
                        "分析画面 · {}",
                        media::timestamp(time)
                    )));
                    ctx.request_repaint();
                },
            )?))
        });
    }

    fn edit_cut(&mut self, action: i8) {
        let position = self.position();
        let Some(analysis) = self.analysis.as_mut() else {
            return;
        };
        let analysis = Arc::make_mut(analysis);
        let actual = analysis.frame_at(position);
        let remove = action != 1;
        let add = action != -1;
        if add && actual == 0 {
            self.report("第一帧已经是镜头起点", true);
            return;
        }
        if remove {
            let Some(selected) = self.selected_cut else {
                return;
            };
            analysis.cuts.retain(|cut| *cut != selected);
        }
        self.selected_cut = if add {
            let position = analysis.cuts.partition_point(|cut| *cut < actual);
            if analysis.cuts.get(position) != Some(&actual) {
                analysis.cuts.insert(position, actual);
            }
            Some(actual)
        } else {
            None
        };
        analysis.automatic_threshold = None;
        self.report("切点已更新，导出会使用这份切点", false);
    }

    fn compare_cut(&mut self) {
        let (Some(cut), Some(analysis), Some(source)) = (
            self.selected_cut,
            self.analysis.as_ref(),
            self.media[0].clone(),
        ) else {
            return;
        };
        let (before, after) = (analysis.frames[cut - 1].time, analysis.frames[cut].time);
        self.stop();
        self.job("正在打开切点两侧画面", move |_, _, _| {
            let a = Preview::open(&source, before, (720, 480))?;
            let b = Preview::open(&source, after, (720, 480))?;
            Ok(Job::CutPair(view(&a), view(&b), after))
        });
    }

    fn sync(&mut self) {
        let result = (|| -> Result<(i64, i64)> {
            let a = media::parse_time(&self.sync_a)?;
            let b = media::parse_time(&self.sync_b)?;
            media::verify_time(a, self.media[0].as_ref().context("请打开 A 视频")?)?;
            media::verify_time(b, self.media[1].as_ref().context("请打开 B 视频")?)?;
            Ok((a, b - a))
        })();
        match result {
            Ok((a, offset)) => {
                self.offset = offset;
                self.seek(a);
            }
            Err(error) => self.report(error.to_string(), true),
        }
    }

    fn output_parent(&self, source: &Media) -> PathBuf {
        self.export_dir
            .clone()
            .unwrap_or_else(|| source.path.parent().unwrap().to_owned())
    }

    fn timeline_options(&self, capture: bool) -> Result<Options> {
        let mut options = self.options.clone();
        options.ocr = self.ocr_enabled.then(|| self.lang.clone());
        if capture {
            options.mode = Mode::Single;
            options.pngs = true;
            options.sheets = false;
            options.start = self.position();
            options.end = None;
        } else {
            options.start = media::parse_time(&self.start_text)?;
            options.end = None;
            if options.mode != Mode::Single && !self.end_text.trim().is_empty() {
                options.end = Some(media::parse_time(&self.end_text)?);
            }
        }
        options.validate()?;
        Ok(options)
    }

    fn saved_timeline(&self) -> Option<&Timeline> {
        let source = self.media[0].as_ref()?;
        let timeline = self.timeline.as_ref()?;
        let options = self.timeline_options(false).ok()?;
        let recipe = export::Recipe::new(&options, self.analysis.as_deref());
        (timeline.path.parent() == Some(self.output_parent(source).as_path())
            && timeline.recipe == recipe)
            .then_some(timeline)
    }

    fn export_video(&mut self, capture: bool) {
        let Some(source) = self.media[0].clone() else {
            return;
        };
        match self.timeline_options(capture) {
            Ok(options) => self.start_export(source, options, true),
            Err(error) => self.report(error.to_string(), true),
        }
    }

    fn start_export(&mut self, source: Media, options: Options, open_existing: bool) {
        let parent = self.output_parent(&source);
        let analysis = self.analysis.clone();
        self.job(
            "正在检查已保存的时间轴",
            move |tx, cancel, ctx| {
                let progress = |progress| {
                    let _ = tx.send(Message::ExportProgress(progress));
                    ctx.request_repaint();
                };
                let recipe = export::Recipe::new(&options, analysis.as_deref());
                if let Some(path) =
                    export::existing_output(&source, &parent, &recipe, analysis.as_deref())
                {
                    return Ok(Job::Timeline(
                        Timeline { path, recipe },
                        analysis,
                        open_existing,
                    ));
                }
                let scan_needed = analysis.is_none();
                let analysis = if let Some(analysis) = analysis {
                    analysis
                } else {
                    progress(export::Progress::Index {
                        time: 0,
                        duration: source.duration,
                    });
                    Arc::new(export::scan(&source, options.threshold, &cancel, |time| {
                        progress(export::Progress::Index {
                            time,
                            duration: source.duration,
                        });
                    })?)
                };
                if scan_needed
                    && let Some(path) =
                        export::existing_output(&source, &parent, &recipe, Some(&analysis))
                {
                    return Ok(Job::Timeline(
                        Timeline { path, recipe },
                        Some(analysis),
                        open_existing,
                    ));
                }
                let output = export::unique_output(&source, &parent, "时间轴");
                export::export(
                    &source,
                    &output,
                    &options,
                    Some(&analysis),
                    &cancel,
                    progress,
                )?;
                Ok(Job::Timeline(
                    Timeline {
                        path: output,
                        recipe,
                    },
                    Some(analysis),
                    false,
                ))
            },
        );
        self.export_fraction = Some(0.0);
    }

    fn export_pair(&mut self) {
        let (Some(a), Some(b), Some(left), Some(right)) = (
            self.media[0].clone(),
            self.media[1].clone(),
            self.views[0].clone(),
            self.views[1].clone(),
        ) else {
            return;
        };
        let parent = self.output_parent(&a);
        let (note, offset, lang) = (
            self.note.clone(),
            self.offset,
            self.ocr_enabled.then(|| self.lang.clone()),
        );
        self.job("正在保存 A/B 对照", move |_, _, _| {
            Ok(Job::Comparison(export::comparison(
                (&a, &left.frame),
                (&b, &right.frame),
                offset,
                &parent,
                &note,
                lang.as_deref(),
            )?))
        });
    }

    fn ocr_preview(&mut self) {
        let (Some(source), Some(current)) = (self.media[0].clone(), &self.views[0]) else {
            return;
        };
        let time = current.frame.stamp.time;
        let lang = self.lang.clone();
        self.job("正在本地识别当前帧", move |_, _, _| {
            let temp = tempfile::tempdir()?;
            let path = temp.path().join("frame.png");
            Preview::open(&source, time, (source.width, source.height))?
                .picture()
                .image
                .save(&path)?;
            Ok(Job::Ocr(media::language_args(&path, &lang)?, time))
        });
    }

    fn copy(&mut self) {
        if let Some(output) = &self.latest {
            let entry = output.join("READ_FOR_CODEX.md");
            self.ctx.copy_text(format!("读取本地导出入口 {}，直接查看已经导出的时间轴和画面。引用帧的原片时间，分别说明看到了什么、哪些结论还缺画面支持。", entry.display()));
            self.report("已复制给 Codex", false);
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.initialized {
            self.initialized = true;
            if let Some(path) = self.next_initial.take() {
                self.load(0, path);
            }
        }
        self.poll();
        #[cfg(windows)]
        self.poll_recording(ctx);
        if ctx.input(|i| i.viewport().close_requested()) {
            #[cfg(windows)]
            if self.recorder.prevent_close() {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            }
            if self.busy {
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.job_cancel.store(true, Ordering::Relaxed);
            }
        }
        let dropped =
            ctx.input(|input| input.raw.dropped_files.iter().find_map(|f| f.path.clone()));
        #[cfg(windows)]
        let dropped = dropped.filter(|_| !self.recorder.open);
        if let Some(path) = dropped {
            let index = usize::from(self.compare && self.media[0].is_some());
            self.load(index, path);
        }
        self.render_workbench(ctx);
        #[cfg(windows)]
        self.recording_window(ctx);
    }
}

impl Drop for App {
    fn drop(&mut self) {
        self.play_cancel.store(true, Ordering::Relaxed);
        self.job_cancel.store(true, Ordering::Relaxed);
    }
}

fn preview_at(inputs: [Option<Media>; 2], time: i64, offset: i64) -> Result<[Option<View>; 2]> {
    let Some(a) = &inputs[0] else {
        return Ok([None, None]);
    };
    let a = Preview::open(a, time, (1040, 650))?;
    let b_time = time.saturating_add(offset);
    let b = inputs[1]
        .as_ref()
        .filter(|b| b_time >= 0 && (b.duration == 0 || b_time < b.duration))
        .map(|b| Preview::open(b, b_time, (820, 520)))
        .transpose()?;
    Ok([Some(view(&a)), b.as_ref().map(view)])
}

fn play_pair(
    inputs: [Option<Media>; 2],
    start: i64,
    end: i64,
    offset: i64,
    cancel: &AtomicBool,
    send: impl Fn(Result<Box<[Option<View>; 2]>>),
) -> Result<()> {
    let a = inputs[0].as_ref().context("请打开视频")?;
    let mut a = Preview::open(a, start, (960, 600))?;
    if cancel.load(Ordering::Relaxed) {
        return Ok(());
    }
    let mut b = inputs[1]
        .as_ref()
        .map(|b| Preview::open(b, start + offset, (720, 450)))
        .transpose()?;
    ensure!(start >= 0, "预览起点无效");
    send(Ok(Box::new([Some(view(&a)), b.as_ref().map(view)])));
    let clock = Instant::now();
    while !cancel.load(Ordering::Relaxed) {
        let t = start.saturating_add(clock.elapsed().as_micros() as i64);
        let limit = if end > 0 { t.min(end) } else { t };
        let changed_a = a.at(limit)?;
        let changed_b = if let Some(b) = &mut b {
            b.at(limit + offset)?
        } else {
            false
        };
        if (changed_a || changed_b) && !cancel.load(Ordering::Relaxed) {
            send(Ok(Box::new([Some(view(&a)), b.as_ref().map(view)])));
        }
        if (end > 0 && t >= end)
            || a.end_time().is_some_and(|end| t >= end)
            || b.as_ref()
                .and_then(Preview::end_time)
                .is_some_and(|end| t + offset >= end)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}
