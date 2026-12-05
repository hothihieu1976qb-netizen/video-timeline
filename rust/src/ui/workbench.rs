use super::App;
use crate::{
    export::{DEFAULT_SHEET_FRAMES, Mode, Options},
    media::{self, SECOND},
};
use eframe::egui::{
    self, Align, Align2, Button, Color32, FontId, Frame, Label, Layout, Margin, Rect, RichText,
    Sense, Stroke, StrokeKind, TextStyle, Vec2,
};

const DESK: Color32 = Color32::from_rgb(25, 30, 37);
const PANEL: Color32 = Color32::from_rgb(32, 39, 48);
const WELL: Color32 = Color32::from_rgb(17, 22, 29);
const LINE: Color32 = Color32::from_rgb(65, 77, 94);
const TEXT: Color32 = Color32::from_rgb(240, 244, 251);
const SECONDARY: Color32 = Color32::from_rgb(178, 192, 211);
const BLUE: Color32 = Color32::from_rgb(148, 194, 253);
const SELECTED: Color32 = Color32::from_rgb(47, 67, 92);
const AMBER: Color32 = Color32::from_rgb(249, 179, 106);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum InspectorPage {
    Shots,
    Export,
    Sync,
    Ocr,
}

pub(super) fn install_theme(ctx: &egui::Context) {
    let mut appearance = egui::Visuals::dark();
    appearance.panel_fill = DESK;
    appearance.window_fill = PANEL;
    appearance.extreme_bg_color = WELL;
    appearance.override_text_color = Some(TEXT);
    appearance.selection.bg_fill = SELECTED;
    appearance.selection.stroke = Stroke::new(1.0_f32, BLUE);
    appearance.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, LINE);
    appearance.widgets.noninteractive.fg_stroke.color = SECONDARY;
    for (widget, color) in [
        (
            &mut appearance.widgets.inactive,
            Color32::from_rgb(43, 52, 64),
        ),
        (
            &mut appearance.widgets.hovered,
            Color32::from_rgb(56, 68, 84),
        ),
        (&mut appearance.widgets.active, SELECTED),
        (&mut appearance.widgets.open, SELECTED),
    ] {
        widget.bg_fill = color;
        widget.weak_bg_fill = color;
        widget.bg_stroke = Stroke::new(1.0_f32, LINE);
        widget.fg_stroke.color = TEXT;
        widget.corner_radius = egui::CornerRadius::same(5);
    }
    appearance.widgets.active.bg_stroke.color = BLUE;
    appearance.widgets.hovered.bg_stroke.color = SECONDARY;
    ctx.set_theme(egui::Theme::Dark);
    ctx.set_visuals_of(egui::Theme::Dark, appearance);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.spacing.item_spacing = Vec2::new(8.0, 8.0);
        style.spacing.button_padding = Vec2::new(11.0, 6.0);
        style.spacing.interact_size.y = 31.0;
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(20.0)),
            (TextStyle::Body, FontId::proportional(15.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Small, FontId::proportional(13.0)),
            (TextStyle::Monospace, FontId::monospace(14.0)),
        ]
        .into();
    });
}

pub(super) fn primary(label: &str) -> Button<'_> {
    Button::new(RichText::new(label).color(WELL).strong())
        .fill(BLUE)
        .min_size(Vec2::new(88.0, 33.0))
}

pub(super) fn sheet_frames_picker(ui: &mut egui::Ui, options: &mut Options) {
    if options.sheets {
        ui.horizontal(|ui| {
            ui.label("每张拼图帧数");
            ui.add(egui::DragValue::new(&mut options.sheet_frames).range(1..=DEFAULT_SHEET_FRAMES));
        });
    }
}

fn tab(ui: &mut egui::Ui, label: &str, selected: bool, width: f32) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    if selected || response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink2(Vec2::new(0.0, 2.0)), 5.0, SELECTED);
    }
    if selected {
        let x = rect.center().x;
        ui.painter().line_segment(
            [
                egui::pos2(x - 14.0, rect.bottom() - 2.0),
                egui::pos2(x + 14.0, rect.bottom() - 2.0),
            ],
            Stroke::new(2.0_f32, BLUE),
        );
    }
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.shrink(1.0),
            5.0,
            Stroke::new(1.0_f32, BLUE),
            StrokeKind::Inside,
        );
    }
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(14.0),
        if selected || response.hovered() {
            TEXT
        } else {
            SECONDARY
        },
    );
    response.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    response.clicked()
}

fn note(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).color(SECONDARY));
}

fn time_entry(value: &mut String, width: f32) -> egui::TextEdit<'_> {
    egui::TextEdit::singleline(value)
        .font(TextStyle::Monospace)
        .desired_width(width)
        .margin(Margin::symmetric(7, 5))
}

fn scale_time(t: i64, subsecond: bool) -> String {
    let seconds = t / SECOND;
    let cents = t / 10_000 % 100;
    if seconds >= 3600 {
        format!(
            "{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        )
    } else if subsecond {
        format!("{:02}:{:02}.{:02}", seconds / 60, seconds % 60, cents)
    } else {
        format!("{:02}:{:02}", seconds / 60, seconds % 60)
    }
}

impl App {
    pub(super) fn render_workbench(&mut self, ctx: &egui::Context) {
        self.playback_keys(ctx);
        egui::TopBottomPanel::top("workbench_header")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(20, 10)),
            )
            .show(ctx, |ui| self.workbench_header(ui));
        egui::TopBottomPanel::bottom("workbench_status")
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(20, 6)),
            )
            .show(ctx, |ui| self.workbench_status(ui));
        let max_width = (ctx.content_rect().width() * 0.39).clamp(314.0, 435.0);
        egui::SidePanel::right("review_inspector")
            .default_width(328.0)
            .min_width(300.0)
            .max_width(max_width)
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .inner_margin(Margin::symmetric(16, 14)),
            )
            .show(ctx, |ui| self.workbench_inspector(ui));
        egui::CentralPanel::default()
            .frame(
                Frame::new()
                    .fill(DESK)
                    .inner_margin(Margin::symmetric(18, 12)),
            )
            .show(ctx, |ui| self.workbench_viewer(ui));
    }

    fn workbench_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let (icon, _) = ui.allocate_exact_size(Vec2::new(25.0, 25.0), Sense::hover());
            let icon = icon.shrink(2.0);
            ui.painter().rect_filled(icon, 6.0, SELECTED);
            let rail = icon.center().y + 3.0;
            ui.painter().line_segment(
                [
                    egui::pos2(icon.left() + 4.0, rail),
                    egui::pos2(icon.right() - 4.0, rail),
                ],
                Stroke::new(1.5_f32, BLUE),
            );
            ui.painter().line_segment(
                [
                    egui::pos2(icon.center().x, icon.top() + 4.0),
                    egui::pos2(icon.center().x, icon.bottom() - 4.0),
                ],
                Stroke::new(1.5_f32, BLUE),
            );
            ui.label(RichText::new("视频时间轴").size(21.0).strong());
            ui.add_space(14.0);
            if tab(ui, "单片审查", !self.compare, 88.0) && self.compare {
                self.compare = false;
                self.inspector = InspectorPage::Shots;
                self.seek(self.position());
            }
            if tab(ui, "A/B 对照", self.compare, 88.0) && !self.compare {
                self.compare = true;
                self.inspector = InspectorPage::Sync;
                self.seek(self.position());
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                #[cfg(windows)]
                self.recording_button(ui);
                if self.compare {
                    let open_b = if self.media[0].is_some() && self.media[1].is_none() {
                        primary("打开 B")
                    } else {
                        Button::new("打开 B")
                    };
                    if ui
                        .add_enabled(!self.busy && self.media[0].is_some(), open_b)
                        .clicked()
                    {
                        self.choose(1);
                    }
                }
                let open = if self.compare {
                    "打开 A"
                } else {
                    "打开视频"
                };
                let open = if self.media[0].is_none() {
                    primary(open)
                } else {
                    Button::new(open)
                };
                if ui.add_enabled(!self.busy, open).clicked() {
                    self.choose(0);
                }
            });
        });
    }

    fn workbench_status(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(fraction) = self.export_fraction {
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .desired_width(168.0)
                        .desired_height(16.0)
                        .fill(BLUE)
                        .show_percentage(),
                );
            } else if self.busy {
                ui.spinner();
            }
            if self.busy && ui.small_button("取消").clicked() {
                self.job_cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            let action_width = if self.latest.is_some() { 224.0 } else { 0.0 };
            let label_width = (ui.available_width() - action_width).max(80.0);
            let color = if self.error {
                Color32::LIGHT_RED
            } else {
                SECONDARY
            };
            ui.allocate_ui_with_layout(
                Vec2::new(label_width, 22.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    ui.add(
                        Label::new(RichText::new(&self.status).size(13.0).color(color)).truncate(),
                    )
                    .on_hover_text(&self.status);
                },
            );
            if let Some(path) = self.latest.clone() {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.small_button("复制给 Codex").clicked() {
                        self.copy();
                    }
                    if ui.small_button("打开输出").clicked() {
                        if let Err(error) = open::that(path) {
                            self.report(error.to_string(), true);
                        }
                    }
                });
            }
        });
    }

    fn playback_keys(&mut self, ctx: &egui::Context) {
        #[cfg(windows)]
        if self.recorder.open {
            return;
        }
        if ctx.wants_keyboard_input()
            || self.media[0].is_none()
            || self.visual_pending
            || self.seek_drag.is_some()
        {
            return;
        }
        let (play, previous, next) = ctx.input(|input| {
            (
                input.key_pressed(egui::Key::Space),
                input.key_pressed(egui::Key::ArrowLeft),
                input.key_pressed(egui::Key::ArrowRight),
            )
        });
        if play {
            self.play();
        } else if previous && self.position() > 0 {
            self.seek(self.position().saturating_sub(1));
        } else if next {
            if let Some(next) = self.views[0].as_ref().and_then(|v| v.next) {
                self.seek(next);
            }
        }
    }

    fn workbench_viewer(&mut self, ui: &mut egui::Ui) {
        let preview_label = if self.cut_view {
            "切点对照"
        } else {
            "播放预览"
        };
        ui.horizontal(|ui| {
            ui.heading(preview_label);
            if self.visual_pending {
                ui.spinner();
            }
            if self.cut_view {
                if ui.small_button("返回播放预览").clicked() {
                    self.seek(self.cursor);
                }
            } else if let Some(media) = self.media[0].as_ref() {
                let name = media::file_name(&media.path);
                ui.add(Label::new(RichText::new(&name).color(SECONDARY)).truncate())
                    .on_hover_text(name);
            }
        });
        egui::TopBottomPanel::bottom("timeline_dock")
            .show_separator_line(false)
            .frame(
                Frame::new()
                    .fill(PANEL)
                    .stroke(Stroke::new(1.0_f32, LINE))
                    .corner_radius(8)
                    .inner_margin(Margin::symmetric(13, 8)),
            )
            .show_inside(ui, |ui| {
                self.timeline_ruler(ui);
                self.playback_controls(ui);
            });
        let width = ui.available_width();
        let height = (ui.available_height() - 10.0).max(120.0);
        if self.compare || self.cut_view {
            let width = (width - 10.0) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                self.preview_tile(
                    ui,
                    0,
                    if self.cut_view {
                        "上一镜尾帧"
                    } else {
                        "版本 A"
                    },
                    Vec2::new(width, height),
                );
                self.preview_tile(
                    ui,
                    1,
                    if self.cut_view {
                        "下一镜首帧"
                    } else {
                        "版本 B"
                    },
                    Vec2::new(width, height),
                );
            });
        } else {
            self.preview_tile(ui, 0, "", Vec2::new(width, height));
        }
    }

    fn preview_tile(&self, ui: &mut egui::Ui, index: usize, label: &str, target: Vec2) {
        let (tile, _) = ui.allocate_exact_size(target, Sense::hover());
        let painter = ui.painter().with_clip_rect(tile);
        painter.rect_filled(tile, 8.0, WELL);
        painter.rect_stroke(tile, 8.0, Stroke::new(1.0_f32, LINE), StrokeKind::Inside);
        let mut line = tile.top();
        if !label.is_empty() {
            line += 40.0;
            painter.line_segment(
                [
                    egui::pos2(tile.left() + 1.0, line),
                    egui::pos2(tile.right() - 1.0, line),
                ],
                Stroke::new(1.0_f32, LINE),
            );
            painter.text(
                tile.left_top() + Vec2::new(13.0, 20.0),
                Align2::LEFT_CENTER,
                label,
                FontId::proportional(14.0),
                TEXT,
            );
            if let Some(view) = &self.views[index] {
                painter.text(
                    tile.right_top() + Vec2::new(-13.0, 20.0),
                    Align2::RIGHT_CENTER,
                    media::timestamp(view.frame.stamp.time),
                    FontId::monospace(13.0),
                    BLUE,
                );
            }
        }
        let body = Rect::from_min_max(
            egui::pos2(tile.left() + 8.0, line + 8.0),
            tile.right_bottom() - Vec2::splat(8.0),
        );
        if let Some(texture) = &self.textures[index] {
            let size = texture.size_vec2();
            let fit = (body.width() / size.x).min(body.height() / size.y);
            painter.image(
                texture.id(),
                Rect::from_center_size(body.center(), size * fit),
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        } else {
            let text = match (&self.media[index], self.visual_pending) {
                (Some(_), true) => "正在定位画面…",
                (Some(_), false) => "该时刻没有同步画面",
                (None, _) if index == 1 => "打开视频 B 开始对照",
                (None, _) => "拖入本地视频，或点击「打开视频」",
            };
            painter.text(
                body.center(),
                Align2::CENTER_CENTER,
                text,
                FontId::proportional(16.0),
                SECONDARY,
            );
        }
    }

    fn timeline_ruler(&mut self, ui: &mut egui::Ui) {
        let total = self.duration();
        let current = self.seek_drag.unwrap_or(if self.cut_view {
            self.cursor
        } else {
            self.position()
        });
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(media::timestamp(current))
                    .monospace()
                    .size(18.0)
                    .color(BLUE),
            );
            ui.label(
                RichText::new(format!("/ {}", media::timestamp(total)))
                    .monospace()
                    .size(13.0)
                    .color(SECONDARY),
            );
            if let Some(a) = &self.media[0] {
                let mut specs = format!("{} × {}", a.width, a.height);
                if let Some(rate) = a.rate {
                    specs += &format!("  /  {rate:.2} fps");
                }
                if ui.available_width() > 162.0 {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(
                            Label::new(RichText::new(specs).size(13.0).color(SECONDARY)).truncate(),
                        );
                    });
                }
            }
        });
        let (response, paint) = ui.allocate_painter(
            Vec2::new(ui.available_width(), 50.0),
            if total > 0 {
                Sense::click_and_drag()
            } else {
                Sense::hover()
            },
        );
        let r = response.rect.shrink2(Vec2::new(12.0, 0.0));
        let rail = r.bottom() - 12.0;
        let px = |time: i64| {
            r.left() + r.width() * (time as f64 / total.max(1) as f64).clamp(0.0, 1.0) as f32
        };
        let time_at = |x: f32| {
            (((x - r.left()) / r.width()).clamp(0.0, 1.0) as f64 * total as f64).round() as i64
        };
        if total > 0 {
            let slots = ((r.width() / 98.0) as i64).clamp(2, 14);
            let desired = (total / slots).max(1);
            let steps = [
                10_000,
                20_000,
                50_000,
                100_000,
                200_000,
                500_000,
                SECOND,
                2 * SECOND,
                5 * SECOND,
                10 * SECOND,
                15 * SECOND,
                30 * SECOND,
                60 * SECOND,
                120 * SECOND,
                300 * SECOND,
                600 * SECOND,
                1800 * SECOND,
                3600 * SECOND,
            ];
            let step = steps.into_iter().find(|&s| s >= desired).unwrap_or(desired);
            for tick in (0..total).step_by(step as usize) {
                let x = px(tick);
                if r.right() - x < 52.0 && tick > 0 {
                    continue;
                }
                paint.text(
                    egui::pos2(x, r.top() + 1.0),
                    Align2::LEFT_TOP,
                    scale_time(tick, step < SECOND),
                    FontId::monospace(12.0),
                    SECONDARY,
                );
                paint.line_segment(
                    [egui::pos2(x, rail - 11.0), egui::pos2(x, rail - 5.0)],
                    Stroke::new(1.0_f32, LINE),
                );
            }
        }
        paint.line_segment(
            [egui::pos2(r.left(), rail), egui::pos2(r.right(), rail)],
            Stroke::new(4.0_f32, LINE),
        );
        paint.line_segment(
            [egui::pos2(r.left(), rail), egui::pos2(px(current), rail)],
            Stroke::new(3.0_f32, BLUE),
        );
        if let Some(analysis) = &self.analysis {
            for &cut in &analysis.cuts {
                let x = px(analysis.frames[cut].time);
                let selected = self.selected_cut == Some(cut);
                let color = if selected { TEXT } else { AMBER };
                paint.line_segment(
                    [egui::pos2(x, rail - 7.0), egui::pos2(x, rail + 7.0)],
                    Stroke::new(2.0_f32, color),
                );
                paint.circle_filled(
                    egui::pos2(x, rail - 8.0),
                    if selected { 3.5 } else { 2.5 },
                    color,
                );
            }
        }
        if total > 0 {
            let x = px(current);
            paint.line_segment(
                [egui::pos2(x, rail - 12.0), egui::pos2(x, rail + 8.0)],
                Stroke::new(1.5_f32, BLUE),
            );
            paint.circle_filled(egui::pos2(x, rail), 5.0, BLUE);
        }
        if response.dragged() || response.drag_started() {
            if self.playing {
                self.stop();
            }
            if let Some(pointer) = response.interact_pointer_pos() {
                self.seek_drag = Some(time_at(pointer.x));
            }
        }
        if response.drag_stopped() || response.clicked() {
            let nearest = if response.clicked() {
                response.interact_pointer_pos().and_then(|pointer| {
                    self.analysis.as_ref().and_then(|a| {
                        let time = time_at(pointer.x);
                        a.cuts
                            .iter()
                            .copied()
                            .min_by_key(|&i| (a.frames[i].time - time).abs())
                            .filter(|&i| (px(a.frames[i].time) - pointer.x).abs() <= 5.0)
                            .map(|i| (i, a.frames[i].time))
                    })
                })
            } else {
                None
            };
            let drag = self.seek_drag.take();
            if let Some((cut, time)) = nearest {
                self.selected_cut = Some(cut);
                self.seek(time);
            } else if let Some(time) = response
                .interact_pointer_pos()
                .map(|p| time_at(p.x))
                .or(drag)
            {
                self.seek(time);
            }
        }
    }

    fn playback_controls(&mut self, ui: &mut egui::Ui) {
        let ready = self.media[0].is_some() && !self.visual_pending && self.seek_drag.is_none();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(ready, primary(if self.playing { "暂停" } else { "播放" }))
                .on_hover_text("空格键 · 播放或暂停（静音预览）")
                .clicked()
            {
                self.play();
            }
            if ui
                .add_enabled(ready && self.position() > 0, Button::new("上一帧"))
                .on_hover_text("左方向键")
                .clicked()
            {
                self.seek(self.position().saturating_sub(1));
            }
            let next = self.views[0].as_ref().and_then(|v| v.next);
            if ui
                .add_enabled(ready && next.is_some(), Button::new("下一帧"))
                .on_hover_text("右方向键")
                .clicked()
            {
                if let Some(next) = next {
                    self.seek(next);
                }
            }
            ui.separator();
            let time = ui.add(time_entry(&mut self.goto_text, 96.0).hint_text("00:00.000"));
            let enter = time.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if ui.add_enabled(ready, Button::new("定位")).clicked() || (ready && enter) {
                match media::parse_time(&self.goto_text) {
                    Ok(t) => self.seek(t.min(self.duration())),
                    Err(e) => self.report(e.to_string(), true),
                }
            }
            let capture = if self.cut_view {
                "截尾帧 PNG"
            } else if self.compare {
                "截 A 帧 PNG"
            } else {
                "截帧 PNG"
            };
            if ui
                .add_enabled(ready && !self.busy && !self.playing, Button::new(capture))
                .clicked()
            {
                self.export_video(true);
            }
        });
    }

    fn workbench_inspector(&mut self, ui: &mut egui::Ui) {
        let pages: &[(InspectorPage, &str)] = if self.compare {
            &[(InspectorPage::Sync, "同步"), (InspectorPage::Ocr, "OCR")]
        } else {
            &[
                (InspectorPage::Shots, "镜头"),
                (InspectorPage::Export, "导出"),
                (InspectorPage::Ocr, "OCR"),
            ]
        };
        if !pages.iter().any(|(page, _)| *page == self.inspector) {
            self.inspector = pages[0].0;
        }
        let width =
            ((ui.available_width() - 5.0 * (pages.len() - 1) as f32) / pages.len() as f32).floor();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            for &(page, label) in pages {
                if tab(ui, label, self.inspector == page, width) {
                    self.inspector = page;
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("inspector_body", self.inspector as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| match self.inspector {
                InspectorPage::Shots => self.shot_panel(ui),
                InspectorPage::Export => self.export_panel(ui),
                InspectorPage::Sync => self.sync_panel(ui),
                InspectorPage::Ocr => self.ocr_panel(ui),
            });
    }

    fn shot_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("切镜检查");
        ui.horizontal(|ui| {
            if ui
                .add_enabled(self.media[0].is_some() && !self.busy, primary("检测切点"))
                .clicked()
            {
                self.detect_cuts();
            }
            ui.label("阈值");
            ui.add(
                egui::DragValue::new(&mut self.options.threshold)
                    .speed(0.01)
                    .range(0.02..=1.0)
                    .max_decimals(2),
            )
            .on_hover_text("调高阈值会减少自动检测到的切点。");
        });
        let mut action = None;
        let mut jump = None;
        if let Some(analysis) = &self.analysis {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                note(ui, format!("{} 个切点", analysis.cuts.len()));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    note(ui, "原片时间");
                });
            });
            let list_height = (ui.available_height() - 134.0).clamp(80.0, 288.0);
            egui::ScrollArea::vertical()
                .id_salt("cut_rows")
                .max_height(list_height)
                .show_rows(ui, 32.0, analysis.cuts.len(), |ui, rows| {
                    for row in rows {
                        let frame = analysis.cuts[row];
                        let time = analysis.frames[frame].time;
                        let stamp = media::timestamp(time);
                        let selected = self.selected_cut == Some(frame);
                        let (rect, response) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 32.0),
                            Sense::click(),
                        );
                        if selected || response.hovered() {
                            ui.painter().rect_filled(rect, 6.0, SELECTED);
                        }
                        if response.has_focus() {
                            ui.painter().rect_stroke(
                                rect,
                                6.0,
                                Stroke::new(1.0_f32, BLUE),
                                StrokeKind::Inside,
                            );
                        }
                        ui.painter().text(
                            egui::pos2(rect.left() + 10.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            format!("{:02}", row + 1),
                            FontId::monospace(13.0),
                            SECONDARY,
                        );
                        ui.painter().text(
                            egui::pos2(rect.right() - 10.0, rect.center().y),
                            Align2::RIGHT_CENTER,
                            &stamp,
                            FontId::monospace(14.0),
                            TEXT,
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                selected,
                                &stamp,
                            )
                        });
                        if response.clicked() {
                            jump = Some((frame, time));
                        }
                    }
                });
            if analysis.cuts.is_empty() {
                note(ui, "没有检测到切点，可在当前帧手动添加。");
            }
            let edit = !self.busy && !self.playing && !self.visual_pending && !self.cut_view;
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(edit, Button::new("添加"))
                    .on_hover_text("在当前帧添加切点")
                    .clicked()
                {
                    action = Some(1);
                }
                if ui
                    .add_enabled(
                        edit && self.selected_cut.is_some(),
                        Button::new("移到当前帧"),
                    )
                    .clicked()
                {
                    action = Some(0);
                }
                if ui
                    .add_enabled(edit && self.selected_cut.is_some(), Button::new("删除"))
                    .clicked()
                {
                    action = Some(-1);
                }
            });
            if ui
                .add_enabled(
                    self.selected_cut.is_some() && !self.busy,
                    Button::new("并排查看首尾帧"),
                )
                .clicked()
            {
                self.compare_cut();
            }
        } else {
            note(ui, "检测后的切点可从时间轴或列表打开。");
        }
        if let Some((cut, time)) = jump {
            self.selected_cut = Some(cut);
            self.seek(time);
        }
        if let Some(action) = action {
            self.edit_cut(action);
        }
    }

    fn export_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("生成视频时间轴");
        ui.label("取帧方式");
        egui::ComboBox::from_id_salt("export_mode")
            .width(ui.available_width())
            .selected_text(match self.options.mode {
                Mode::Shots => "镜头首尾 + 间隔取帧",
                Mode::All => "所选区间逐帧",
                Mode::Single => "单个时刻截帧",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.options.mode, Mode::Shots, "镜头首尾 + 间隔取帧");
                ui.selectable_value(&mut self.options.mode, Mode::All, "所选区间逐帧");
                ui.selectable_value(&mut self.options.mode, Mode::Single, "单个时刻截帧");
            });
        ui.horizontal_wrapped(|ui| {
            ui.label(if self.options.mode == Mode::Single {
                "时刻"
            } else {
                "开始"
            });
            ui.add(time_entry(&mut self.start_text, 72.0));
            if self.options.mode != Mode::Single {
                ui.label("结束");
                ui.add(time_entry(&mut self.end_text, 88.0).hint_text("到片尾"));
            }
        });
        if self.options.mode == Mode::Shots {
            ui.horizontal(|ui| {
                ui.label("采样帧率");
                ui.add(
                    egui::DragValue::new(&mut self.options.fps)
                        .speed(0.1)
                        .range(0.05..=240.0)
                        .suffix(" fps"),
                );
            });
        }
        ui.separator();
        ui.label("输出内容");
        ui.checkbox(&mut self.options.sheets, "带时间戳的分镜拼图");
        sheet_frames_picker(ui, &mut self.options);
        ui.checkbox(&mut self.options.pngs, "原分辨率 PNG");
        ui.checkbox(&mut self.ocr_enabled, "识别画面文字");
        ui.separator();
        self.output_picker(ui);
        ui.add_space(4.0);
        let label = if let Some(timeline) = self.saved_timeline() {
            ui.small(format!("已保存 · {}", media::file_name(&timeline.path)));
            "打开已生成的时间轴"
        } else {
            "生成时间轴"
        };
        if ui
            .add_enabled(
                self.media[0].is_some() && !self.busy,
                primary(label).min_size(Vec2::new(ui.available_width(), 36.0)),
            )
            .clicked()
        {
            self.export_video(false);
        }
    }

    fn sync_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("同步两版视频");
        let names = [("A", self.media[0].as_ref()), ("B", self.media[1].as_ref())];
        for (key, media) in names {
            let name = media.map_or_else(|| "待导入".to_owned(), |m| media::file_name(&m.path));
            ui.add(
                Label::new(RichText::new(format!("{key}   {name}")).color(SECONDARY)).truncate(),
            )
            .on_hover_text(name);
        }
        ui.separator();
        ui.label("对齐时刻");
        note(ui, "填入 A 和 B 中同一个动作的时间。");
        ui.horizontal(|ui| {
            ui.label("A");
            ui.add(time_entry(&mut self.sync_a, 90.0));
            ui.label("B");
            ui.add(time_entry(&mut self.sync_b, 90.0));
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.media[1].is_some() && !self.busy,
                    Button::new("应用同步点"),
                )
                .clicked()
            {
                self.sync();
            }
            ui.label(
                RichText::new(format!("{:+.3} s", self.offset as f64 / SECOND as f64))
                    .monospace()
                    .color(BLUE),
            );
        });
        ui.separator();
        ui.label("审片备注");
        ui.add(
            egui::TextEdit::multiline(&mut self.note)
                .desired_rows(3)
                .desired_width(f32::INFINITY),
        );
        self.output_picker(ui);
        let ready = !self.busy
            && !self.playing
            && !self.visual_pending
            && !self.cut_view
            && self.views[0].is_some()
            && self.views[1].is_some();
        if ui
            .add_enabled(
                ready,
                primary("导出当前 A/B 画面").min_size(Vec2::new(ui.available_width(), 36.0)),
            )
            .clicked()
        {
            self.export_pair();
        }
    }

    fn ocr_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("画面文字");
        ui.label("识别语言");
        egui::ComboBox::from_id_salt("ocr_language")
            .width(ui.available_width())
            .selected_text(match self.lang.as_str() {
                "eng" => "英文",
                "chi_tra+eng" => "繁体中文 + 英文",
                _ => "简体中文 + 英文",
            })
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut self.lang, "chi_sim+eng".into(), "简体中文 + 英文");
                ui.selectable_value(&mut self.lang, "chi_tra+eng".into(), "繁体中文 + 英文");
                ui.selectable_value(&mut self.lang, "eng".into(), "英文");
            });
        ui.checkbox(&mut self.ocr_enabled, "导出时写入识别结果");
        let ready = !self.busy && !self.playing && !self.visual_pending && self.views[0].is_some();
        let current = if self.compare {
            "识别 A 当前画面"
        } else {
            "识别当前画面"
        };
        if ui.add_enabled(ready, primary(current)).clicked() {
            self.ocr_preview();
        }
        if !self.ocr_text.is_empty() {
            ui.separator();
            ui.label("识别结果");
            ui.add(
                egui::TextEdit::multiline(&mut self.ocr_text.as_str())
                    .desired_rows(6)
                    .desired_width(f32::INFINITY),
            );
        }
    }

    fn output_picker(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("输出目录");
            if ui.small_button("更改").clicked() {
                self.export_dir = rfd::FileDialog::new()
                    .pick_folder()
                    .or(self.export_dir.take());
            }
        });
        let folder = self
            .export_dir
            .as_ref()
            .map_or_else(|| "视频所在目录".to_owned(), |p| p.display().to_string());
        ui.add(Label::new(RichText::new(&folder).color(SECONDARY)).truncate())
            .on_hover_text(folder);
    }
}
