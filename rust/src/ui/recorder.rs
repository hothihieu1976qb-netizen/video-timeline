use super::{
    App, Job,
    workbench::{primary, sheet_frames_picker},
};
use crate::{
    export::{Mode, Options},
    media,
    recording::{self, Action, Crop, Draft, Event, Quality, Session, Source, Sources},
};
use anyhow::Context;
use eframe::egui::{self, Color32, RichText, Sense, Stroke, StrokeKind, Vec2};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
    time::Duration,
};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Target {
    #[default]
    Display,
    Window,
    Region,
}

struct Preview {
    texture: egui::TextureHandle,
    source_size: [u32; 2],
}

type PreviewResult = anyhow::Result<(image::RgbaImage, [u32; 2])>;

pub(super) struct Panel {
    pub(super) open: bool,
    sources: Sources,
    target: Target,
    source: Option<Source>,
    preview: Option<Preview>,
    pending_preview: Option<Receiver<PreviewResult>>,
    selection: Option<[egui::Pos2; 2]>,
    fps: u32,
    quality: Quality,
    cursor: bool,
    system_audio: bool,
    microphone: bool,
    delay: u32,
    limit: u32,
    minimize: bool,
    minimized: bool,
    auto_export: bool,
    output: Options,
    ocr: bool,
    last_saved: Option<PathBuf>,
    notice: Option<String>,
    error: Option<String>,
    session: Option<Session>,
    draft: Option<Draft>,
    prompt_save: bool,
    session_output: Option<Options>,
    phase: String,
    recording: bool,
    paused: bool,
    stopping: bool,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            open: false,
            sources: Sources::default(),
            target: Target::Display,
            source: None,
            preview: None,
            pending_preview: None,
            selection: None,
            fps: 30,
            quality: Quality::High,
            cursor: true,
            system_audio: false,
            microphone: false,
            delay: 3,
            limit: 0,
            minimize: false,
            minimized: false,
            auto_export: true,
            output: Options {
                fps: 1.0,
                mode: Mode::Shots,
                ..Options::default()
            },
            ocr: false,
            last_saved: None,
            notice: None,
            error: None,
            session: None,
            draft: None,
            prompt_save: false,
            session_output: None,
            phase: String::new(),
            recording: false,
            paused: false,
            stopping: false,
        }
    }
}

impl Panel {
    fn sources(&self) -> &[(Source, String)] {
        match self.target {
            Target::Display | Target::Region => &self.sources.monitors,
            Target::Window => &self.sources.windows,
        }
    }

    fn choose_source(&mut self, source: Option<Source>) {
        if self.source != source {
            self.source = source;
            self.preview = None;
            self.selection = None;
            self.error = None;
        }
    }

    fn refresh(&mut self) {
        match Sources::enumerate() {
            Ok(sources) => {
                self.sources = sources;
                let source = self
                    .source
                    .filter(|source| self.sources().iter().any(|(id, _)| id == source))
                    .or_else(|| self.sources().first().map(|(id, _)| *id));
                self.choose_source(source);
            }
            Err(error) => self.error = Some(format!("无法列出录制目标：{error:#}")),
        }
    }

    fn preview(&mut self, ctx: &egui::Context) {
        let Some(source) = self.source else { return };
        let (tx, rx) = mpsc::channel();
        self.pending_preview = Some(rx);
        let cursor = self.cursor;
        let monitor = matches!(source, Source::Monitor(_));
        if monitor {
            ctx.send_viewport_cmd(egui::ViewportCommand::ContentProtected(true));
        }
        let ctx = ctx.clone();
        self.error = None;
        std::thread::spawn(move || {
            if monitor {
                // Let the compositor apply capture exclusion before requesting the preview.
                std::thread::sleep(Duration::from_millis(180));
            }
            let _ = tx.send(recording::snapshot(source, cursor));
            ctx.request_repaint();
        });
    }

    fn crop(&self) -> Option<Crop> {
        let [a, b] = self.selection?;
        let size = self.preview.as_ref()?.source_size;
        let x = (a.x.min(b.x) * size[0] as f32).floor() as u32;
        let y = (a.y.min(b.y) * size[1] as f32).floor() as u32;
        let right = ((a.x.max(b.x) * size[0] as f32).ceil() as u32).min(size[0]);
        let bottom = ((a.y.max(b.y) * size[1] as f32).ceil() as u32).min(size[1]);
        let width = right.saturating_sub(x);
        let height = bottom.saturating_sub(y);
        (width >= 2 && height >= 2).then_some(Crop {
            x,
            y,
            width,
            height,
        })
    }

    fn preview_area(&mut self, ui: &mut egui::Ui) {
        let available = Vec2::new(ui.available_width(), 330.0);
        let region = self.target == Target::Region;
        let (canvas, _) = ui.allocate_exact_size(available, Sense::hover());
        ui.painter()
            .rect_filled(canvas, 8.0, Color32::from_rgb(12, 16, 23));
        if let Some(preview) = &self.preview {
            let size = preview.texture.size_vec2();
            let scale = ((canvas.width() - 16.0) / size.x).min((canvas.height() - 16.0) / size.y);
            let image = egui::Rect::from_center_size(canvas.center(), size * scale);
            ui.painter().image(
                preview.texture.id(),
                image,
                egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            if region {
                let response = ui
                    .interact(image, ui.id().with("recording_crop"), Sense::drag())
                    .on_hover_cursor(egui::CursorIcon::Crosshair);
                let relative = |point: egui::Pos2| {
                    egui::pos2(
                        ((point.x - image.left()) / image.width()).clamp(0.0, 1.0),
                        ((point.y - image.top()) / image.height()).clamp(0.0, 1.0),
                    )
                };
                if let Some(pointer) = response.interact_pointer_pos() {
                    if response.drag_started() {
                        let origin = ui
                            .input(|input| input.pointer.press_origin())
                            .unwrap_or(pointer);
                        self.selection = Some([relative(origin), relative(pointer)]);
                    } else if (response.dragged() || response.drag_stopped())
                        && let Some(points) = &mut self.selection
                    {
                        points[1] = relative(pointer);
                    }
                }
                if let Some([a, b]) = self.selection {
                    let at = |point: egui::Pos2| {
                        egui::pos2(
                            image.left() + image.width() * point.x,
                            image.top() + image.height() * point.y,
                        )
                    };
                    let rect = egui::Rect::from_two_pos(at(a), at(b));
                    ui.painter().rect_filled(
                        rect,
                        0.0,
                        Color32::from_rgba_unmultiplied(64, 165, 255, 42),
                    );
                    ui.painter().rect_stroke(
                        rect,
                        0.0,
                        Stroke::new(2.0_f32, Color32::from_rgb(104, 185, 255)),
                        StrokeKind::Inside,
                    );
                }
            }
        } else {
            let text = if self.pending_preview.is_some() {
                "正在读取预览"
            } else {
                "点击「预览画面」查看录制范围"
            };
            ui.painter().text(
                canvas.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(15.0),
                ui.visuals().text_color(),
            );
        }
    }

    fn prevent_stop(&self) -> bool {
        self.session.is_some() && !self.stopping
    }

    pub(super) fn prevent_close(&mut self) -> bool {
        if self.draft.is_some() {
            self.open = true;
            return true;
        }
        if let Some(session) = &self.session {
            if !self.stopping {
                session.send(Action::Stop);
                self.stopping = true;
                self.phase = "正在结束录制".into();
            }
            return true;
        }
        false
    }

    fn start(&mut self, ctx: &egui::Context, lang: &str) {
        let Some(source) = self.source else { return };
        let crop = (self.target == Target::Region)
            .then(|| self.crop())
            .flatten();
        if self.target == Target::Region && crop.is_none() {
            return;
        }
        let mut output = self.output.clone();
        output.ocr = self.ocr.then(|| lang.to_owned());
        if self.auto_export
            && let Err(error) = output.validate()
        {
            self.error = Some(error.to_string());
            return;
        }
        self.error = None;
        self.notice = None;
        self.phase = "正在准备录屏设备".into();
        self.session_output = self.auto_export.then_some(output);
        self.stopping = false;
        self.paused = false;
        self.minimized = false;
        self.recording = false;
        if matches!(source, Source::Monitor(_)) {
            ctx.send_viewport_cmd(egui::ViewportCommand::ContentProtected(true));
        }
        self.session = Some(Session::start(recording::Settings {
            source,
            crop,
            fps: self.fps,
            quality: self.quality,
            cursor: self.cursor,
            system_audio: self.system_audio,
            microphone: self.microphone,
            delay: Duration::from_secs(u64::from(self.delay)),
            limit: (self.limit > 0).then(|| Duration::from_secs(u64::from(self.limit))),
        }));
    }

    pub(super) fn save_failed(&mut self, draft: Draft, options: Option<Options>, error: String) {
        self.draft = Some(draft);
        self.session_output = options;
        self.error = Some(error);
        self.open = true;
    }
}

impl App {
    pub(super) fn recording_button(&mut self, ui: &mut egui::Ui) {
        let recorder = &mut self.recorder;
        let text = if recorder.session.is_some() {
            RichText::new("● 录屏控制").color(Color32::from_rgb(255, 135, 142))
        } else if recorder.draft.is_some() {
            RichText::new("录屏待保存")
        } else {
            RichText::new("录屏")
        };
        if ui
            .add_enabled(
                !self.busy || recorder.session.is_some(),
                egui::Button::new(text),
            )
            .clicked()
        {
            recorder.open = true;
            if recorder.session.is_none()
                && recorder.draft.is_none()
                && recorder.pending_preview.is_none()
            {
                recorder.refresh();
            }
        }
    }

    pub(super) fn poll_recording(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.recorder.prompt_save) {
            self.save_recording();
        }
        let recorder = &mut self.recorder;
        if let Some(rx) = &recorder.pending_preview {
            match rx.try_recv() {
                Ok(Ok((image, size))) => {
                    let pixels = egui::ColorImage::from_rgba_unmultiplied(
                        [image.width() as usize, image.height() as usize],
                        image.as_raw(),
                    );
                    recorder.preview = Some(Preview {
                        texture: ctx.load_texture(
                            "recording-preview",
                            pixels,
                            egui::TextureOptions::LINEAR,
                        ),
                        source_size: size,
                    });
                    recorder.selection = None;
                    recorder.pending_preview = None;
                }
                Ok(Err(error)) => {
                    recorder.error = Some(format!("{error:#}"));
                    recorder.pending_preview = None;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    recorder.error = Some("录屏预览提前结束。".into());
                    recorder.pending_preview = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if recorder.pending_preview.is_none() {
                ctx.send_viewport_cmd(egui::ViewportCommand::ContentProtected(false));
            }
        }
        let Some(session) = &recorder.session else {
            return;
        };
        ctx.request_repaint_after(Duration::from_millis(100));
        if self.busy {
            return;
        }
        let result = loop {
            match session.events.try_recv() {
                Ok(Event::Hotkeys { pause, stop }) => {
                    if !pause || !stop {
                        recorder.notice = Some(if !pause && !stop {
                            "两个录屏快捷键均已被占用，请使用面板按钮。".into()
                        } else if !pause {
                            "暂停快捷键已被占用，请使用面板按钮。".into()
                        } else {
                            "停止快捷键已被占用，请使用面板按钮。".into()
                        });
                    }
                    if recorder.minimize && stop && !recorder.stopping {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                        recorder.minimized = true;
                    }
                }
                Ok(Event::Waiting(wait)) if !recorder.stopping => {
                    recorder.phase =
                        format!("{} 秒后开始录制", (wait.as_millis().div_ceil(1000)).max(1));
                }
                Ok(Event::Starting) if !recorder.stopping => {
                    recorder.phase = "正在打开录屏设备".into()
                }
                Ok(Event::Active { elapsed, paused }) if !recorder.stopping => {
                    recorder.recording = true;
                    recorder.paused = paused;
                    let time = media::timestamp(elapsed.as_micros() as i64);
                    let label = if paused { "暂停中" } else { "录制中" };
                    recorder.phase =
                        format!("{label} · {}", time.split('.').next().unwrap_or(&time));
                }
                Ok(Event::Finalizing) => {
                    recorder.stopping = true;
                    recorder.phase = "正在完成录制".into();
                }
                Ok(Event::Finished(result)) => break result,
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => {
                    break Err(anyhow::anyhow!("录屏提前退出"));
                }
            }
        };
        recorder.session = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::ContentProtected(false));
        if recorder.minimized {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            recorder.minimized = false;
        }
        match result {
            Ok(draft) => {
                recorder.notice.clone_from(&draft.notice);
                recorder.draft = Some(draft);
                recorder.open = true;
                recorder.prompt_save = true;
                ctx.request_repaint();
            }
            Err(error) => {
                recorder.error = Some(format!("{error:#}"));
                recorder.open = true;
            }
        }
    }

    fn save_recording(&mut self) {
        let recorder = &mut self.recorder;
        if self.busy || recorder.draft.is_none() {
            return;
        }
        let mut file = rfd::FileDialog::new().set_title("保存录屏");
        if let Some(parent) = recorder.last_saved.as_ref().and_then(|path| path.parent()) {
            file = file.set_directory(parent);
        }
        let Some(path) = file
            .set_file_name("录屏.mp4")
            .add_filter("MP4 视频", &["mp4"])
            .save_file()
        else {
            return;
        };
        let path = path.with_extension("mp4");
        let Some(draft) = recorder.draft.take() else {
            return;
        };
        recorder.last_saved = Some(path.clone());
        recorder.open = false;
        let options = recorder.session_output.take();
        self.job("正在保存录屏", move |_, _, _| {
            let path = match draft.save(&path) {
                Ok(path) => path,
                Err(error) => {
                    return Ok(Job::RecordingSaveFailed(
                        draft,
                        options,
                        format!("{error:#}"),
                    ));
                }
            };
            let notice = draft.notice.clone();
            drop(draft);
            let media = media::probe(&path)
                .with_context(|| format!("录屏已保存到 {}，打开失败", path.display()))?;
            Ok(Job::OpenRecording(media, options, notice))
        });
    }

    pub(super) fn recording_window(&mut self, ctx: &egui::Context) {
        if !self.recorder.open {
            return;
        }
        let recorder = &mut self.recorder;
        let busy = self.busy;
        let mut close = false;
        let mut started = false;
        let mut save = false;
        let modal = if recorder.session.is_some() || recorder.draft.is_some() {
            egui::Modal::new(egui::Id::new("recording-status"))
        } else {
            let id = egui::Id::new("recording-setup");
            let max = ctx.content_rect().size() - Vec2::splat(32.0);
            egui::Modal::new(id)
                .area(egui::Modal::default_area(id).default_size(Vec2::new(836.0, 560.0).min(max)))
        };
        let modal = modal.show(ctx, |ui| {
            if recorder.draft.is_some() {
                ui.set_min_width(354.0);
                ui.heading("录屏已结束");
                ui.label("保存 MP4 后可在时间轴查看录制结果。");
                if let Some(notice) = &recorder.notice {
                    ui.small(notice);
                }
                if let Some(error) = &recorder.error {
                    ui.colored_label(Color32::LIGHT_RED, error);
                }
                ui.horizontal(|ui| {
                    save = ui.add(primary("选择保存位置")).clicked();
                    if ui.button("丢弃录屏").clicked() {
                        recorder.draft = None;
                        recorder.session_output = None;
                        recorder.error = None;
                        recorder.notice = None;
                        close = true;
                    }
                });
                return;
            }
            if recorder.session.is_some() {
                ui.set_min_width(354.0);
                ui.heading(&recorder.phase);
                ui.label("Ctrl+Alt+P  暂停 / 继续    Ctrl+Alt+R  停止");
                if let Some(notice) = &recorder.notice {
                    ui.small(notice);
                }
                ui.horizontal(|ui| {
                    let label = if recorder.paused {
                        "继续录制"
                    } else {
                        "暂停录制"
                    };
                    if ui
                        .add_enabled(
                            recorder.recording && !recorder.stopping,
                            egui::Button::new(label),
                        )
                        .clicked()
                        && let Some(session) = &recorder.session
                    {
                        session.send(Action::Pause);
                    }
                    let label = if recorder.recording {
                        "停止录制"
                    } else {
                        "取消启动"
                    };
                    if ui
                        .add_enabled(recorder.prevent_stop(), primary(label))
                        .clicked()
                    {
                        recorder.prevent_close();
                    }
                });
                return;
            }
            let can_preview = recorder.pending_preview.is_none();
            let ready = !busy
                && can_preview
                && recorder.source.is_some()
                && (recorder.target != Target::Region || recorder.crop().is_some());
            ui.set_width(818.0_f32.min(ctx.content_rect().width() - 60.0));
            ui.horizontal(|ui| {
                ui.heading("录屏");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    close = ui.button("关闭").clicked();
                    if ui
                        .add_enabled(ready, primary("开始录制").min_size(Vec2::new(112.0, 34.0)))
                        .clicked()
                    {
                        recorder.start(ctx, &self.lang);
                        started = recorder.session.is_some();
                    }
                });
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height((ctx.content_rect().height() - 120.0).max(240.0))
                .show(ui, |ui| {
                    ui.columns(2, |columns| {
                        let ui = &mut columns[0];
                        ui.heading("录制范围");
                        ui.add_space(4.0);
                        ui.add_enabled_ui(can_preview, |ui| {
                            let target = recorder.target;
                            ui.horizontal(|ui| {
                                ui.selectable_value(
                                    &mut recorder.target,
                                    Target::Display,
                                    "显示器",
                                );
                                ui.selectable_value(&mut recorder.target, Target::Window, "窗口");
                                ui.selectable_value(
                                    &mut recorder.target,
                                    Target::Region,
                                    "自定义区域",
                                );
                            });
                            if target != recorder.target {
                                recorder.preview = None;
                                recorder.selection = None;
                                recorder.refresh();
                            }
                            let selected = recorder
                                .sources()
                                .iter()
                                .find(|(id, _)| Some(*id) == recorder.source)
                                .map_or("请选择录制目标", |(_, label)| label);
                            let mut source = recorder.source;
                            egui::ComboBox::from_id_salt("recording-source")
                                .selected_text(selected)
                                .width((ui.available_width() - 74.0).clamp(158.0, 322.0))
                                .show_ui(ui, |ui| {
                                    for (id, label) in recorder.sources() {
                                        ui.selectable_value(&mut source, Some(*id), label);
                                    }
                                });
                            recorder.choose_source(source);
                            ui.horizontal(|ui| {
                                if ui.small_button("刷新列表").clicked() {
                                    recorder.refresh();
                                }
                                if ui
                                    .add_enabled(
                                        recorder.source.is_some(),
                                        egui::Button::new("预览画面"),
                                    )
                                    .clicked()
                                {
                                    recorder.preview(ctx);
                                }
                            });
                        });
                        recorder.preview_area(ui);
                        if recorder.target == Target::Region {
                            if let Some(crop) = recorder.crop() {
                                ui.label(format!(
                                    "选区 {} × {} px · 左上角 {}, {}",
                                    crop.width, crop.height, crop.x, crop.y
                                ));
                            } else {
                                ui.label("在预览中拖出需要录制的区域");
                            }
                        }

                        let ui = &mut columns[1];
                        ui.heading("录制设置");
                        ui.add_space(4.0);
                        ui.horizontal(|ui| {
                            ui.label("帧率");
                            egui::ComboBox::from_id_salt("recording-fps")
                                .selected_text(format!("{} fps", recorder.fps))
                                .show_ui(ui, |ui| {
                                    for fps in [15, 24, 25, 30, 50, 60] {
                                        ui.selectable_value(
                                            &mut recorder.fps,
                                            fps,
                                            format!("{fps} fps"),
                                        );
                                    }
                                });
                            ui.label("画质");
                            egui::ComboBox::from_id_salt("recording-quality")
                                .selected_text(match recorder.quality {
                                    Quality::Standard => "标准",
                                    Quality::High => "高画质",
                                })
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut recorder.quality,
                                        Quality::Standard,
                                        "标准",
                                    );
                                    ui.selectable_value(
                                        &mut recorder.quality,
                                        Quality::High,
                                        "高画质",
                                    );
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.checkbox(&mut recorder.cursor, "鼠标光标");
                            ui.checkbox(&mut recorder.system_audio, "系统声音");
                            ui.checkbox(&mut recorder.microphone, "麦克风");
                        });
                        ui.horizontal(|ui| {
                            ui.label("开始延时");
                            ui.add(
                                egui::DragValue::new(&mut recorder.delay)
                                    .range(0..=86400)
                                    .suffix(" 秒"),
                            );
                            ui.label("时长上限");
                            ui.add(
                                egui::DragValue::new(&mut recorder.limit)
                                    .range(0..=86400)
                                    .suffix(" 秒"),
                            )
                            .on_hover_text("0 表示录到手动停止");
                        });
                        ui.checkbox(&mut recorder.minimize, "开始录制时最小化工作台");
                        ui.add_space(12.0);
                        ui.separator();
                        ui.heading("录制结束");
                        ui.checkbox(&mut recorder.auto_export, "自动生成时序包");
                        ui.add_enabled_ui(recorder.auto_export, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.checkbox(&mut recorder.output.pngs, "原分辨率 PNG");
                                ui.checkbox(&mut recorder.output.sheets, "分镜拼图");
                                ui.checkbox(&mut recorder.ocr, "画面 OCR");
                            });
                            sheet_frames_picker(ui, &mut recorder.output);
                            ui.horizontal(|ui| {
                                ui.label("每秒选帧");
                                ui.add(
                                    egui::DragValue::new(&mut recorder.output.fps)
                                        .range(0.1..=60.0)
                                        .speed(0.1),
                                );
                            });
                        });
                        ui.add_space(10.0);
                        ui.small("Ctrl+Alt+P  暂停 / 继续");
                        ui.small("Ctrl+Alt+R  停止并保存");
                    });
                    if let Some(error) = &recorder.error {
                        ui.colored_label(Color32::LIGHT_RED, error);
                    }
                    if let Some(notice) = &recorder.notice {
                        ui.label(notice);
                    }
                });
        });
        if recorder.session.is_none() && (close || modal.should_close()) {
            recorder.open = false;
        }
        if started {
            self.stop();
        }
        if save {
            self.save_recording();
        }
    }
}
