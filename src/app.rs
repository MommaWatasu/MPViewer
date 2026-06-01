use crate::decoder::{self, DecoderCommand, DecoderMessage, DecoderThread};
use crate::parser::{self, MotionPhotoFile, MotionPhotoFormat};
use crate::ui::{controls, image_view};
use egui::TextureHandle;
use std::path::PathBuf;

#[derive(Debug, PartialEq)]
pub enum AppState {
    Empty,
    StillOnly,
    VideoReady,
    Playing,
    Paused,
    Ended,
}

pub struct App {
    state: AppState,
    motion_photo: Option<MotionPhotoFile>,
    still_texture: Option<TextureHandle>,
    video_texture: Option<TextureHandle>,
    decoder: Option<DecoderThread>,
    playback_pos_secs: f64,
    video_duration_secs: f64,
    status_msg: String,
    /// File picked via dialog (processed on next frame to have ctx available)
    pending_file: Option<PathBuf>,
}

impl App {
    pub fn new() -> Self {
        Self {
            state: AppState::Empty,
            motion_photo: None,
            still_texture: None,
            video_texture: None,
            decoder: None,
            playback_pos_secs: 0.0,
            video_duration_secs: 0.0,
            status_msg: "Motion Photoファイルを開いてください".to_string(),
            pending_file: None,
        }
    }

    fn open_file_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("JPEG / Motion Photo", &["jpg", "jpeg"])
            .pick_file()
        {
            self.pending_file = Some(path);
        }
    }

    fn load_file(&mut self, path: PathBuf, ctx: &egui::Context) {
        // Stop existing decoder
        if let Some(dec) = &self.decoder {
            let _ = dec.cmd_tx.send(DecoderCommand::Stop);
        }
        self.decoder = None;
        self.video_texture = None;
        self.still_texture = None;
        self.playback_pos_secs = 0.0;
        self.video_duration_secs = 0.0;

        let filename = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        match parser::load_motion_photo(&path) {
            Ok(mp) => {
                // Load JPEG still
                self.still_texture =
                    image_view::load_jpeg_texture(ctx, "still", &mp.jpeg_bytes);

                let format_label = match &mp.format {
                    MotionPhotoFormat::NewFormat => "新形式 (Camera:MotionPhoto)".to_string(),
                    MotionPhotoFormat::OldFormat { micro_video_offset } => {
                        format!("旧形式 (GCamera:MicroVideo, offset={})", micro_video_offset)
                    }
                };

                if !mp.mp4_bytes.is_empty() {
                    self.decoder = Some(decoder::spawn(mp.mp4_bytes.clone()));
                    self.state = AppState::VideoReady;
                    self.status_msg = format!("{} — {} — 動画あり", filename, format_label);
                } else {
                    self.state = AppState::StillOnly;
                    self.status_msg = format!("{} — {} — 静止画のみ", filename, format_label);
                }

                self.motion_photo = Some(mp);
            }
            Err(e) => {
                self.state = AppState::Empty;
                self.status_msg = format!("エラー: {}", e);
            }
        }
    }

    fn toggle_play(&mut self) {
        match self.state {
            AppState::VideoReady | AppState::Paused | AppState::Ended => {
                if let Some(dec) = &self.decoder {
                    if self.state == AppState::Ended {
                        // Restart: seek to beginning
                        let _ = dec.cmd_tx.send(DecoderCommand::Seek(0.0));
                    }
                    let _ = dec.cmd_tx.send(DecoderCommand::Play);
                }
                self.state = AppState::Playing;
            }
            AppState::Playing => {
                if let Some(dec) = &self.decoder {
                    let _ = dec.cmd_tx.send(DecoderCommand::Pause);
                }
                self.state = AppState::Paused;
            }
            _ => {}
        }
    }

    fn seek(&mut self, t: f64) {
        if let Some(dec) = &self.decoder {
            let _ = dec.cmd_tx.send(DecoderCommand::Seek(t));
            if self.state == AppState::Paused || self.state == AppState::Ended {
                let _ = dec.cmd_tx.send(DecoderCommand::Play);
                self.state = AppState::Playing;
            }
        }
    }

    fn poll_decoder(&mut self, ctx: &egui::Context) {
        let dec = match &self.decoder {
            Some(d) => d,
            None => return,
        };

        while let Ok(msg) = dec.frame_rx.try_recv() {
            match msg {
                DecoderMessage::Frame(frame) => {
                    let color_image = egui::ColorImage::from_rgba_unmultiplied(
                        [frame.width as usize, frame.height as usize],
                        &frame.rgba,
                    );
                    match &mut self.video_texture {
                        Some(t) => t.set(color_image, egui::TextureOptions::LINEAR),
                        None => {
                            self.video_texture = Some(ctx.load_texture(
                                "video_frame",
                                color_image,
                                egui::TextureOptions::LINEAR,
                            ));
                        }
                    }
                    self.playback_pos_secs = frame.pts_secs;
                }
                DecoderMessage::Duration(d) => {
                    self.video_duration_secs = d;
                }
                DecoderMessage::EndOfStream => {
                    self.state = AppState::Ended;
                }
                DecoderMessage::Error(e) => {
                    log::error!("Decoder error: {}", e);
                    self.status_msg = format!("デコードエラー: {}", e);
                }
            }
        }

        if self.state == AppState::Playing {
            ctx.request_repaint();
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Process pending file load (needs ctx for texture upload)
        if let Some(path) = self.pending_file.take() {
            self.load_file(path, ctx);
        }

        // Drain decoder messages and update video texture
        self.poll_decoder(ctx);

        // Handle dropped files
        ctx.input(|i| {
            if let Some(dropped) = i.raw.dropped_files.first() {
                if let Some(path) = dropped.path.clone() {
                    self.pending_file = Some(path);
                }
            }
        });

        // ── Top toolbar ──────────────────────────────────────────────────────
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("📂 ファイルを開く").clicked() {
                    self.open_file_dialog();
                }
                ui.separator();
                ui.label(&self.status_msg);
            });
        });

        // ── Bottom controls ───────────────────────────────────────────────────
        egui::TopBottomPanel::bottom("controls").show(ctx, |ui| {
            ui.add_space(4.0);
            let enabled = matches!(
                self.state,
                AppState::VideoReady | AppState::Playing | AppState::Paused | AppState::Ended
            );
            let is_playing = self.state == AppState::Playing;
            let resp = controls::show_controls(
                ui,
                is_playing,
                &mut self.playback_pos_secs,
                self.video_duration_secs,
                enabled,
            );

            if resp.play_pause_clicked {
                self.toggle_play();
            }
            if let Some(t) = resp.seek_target {
                self.seek(t);
            }
            ui.add_space(4.0);
        });

        // ── Central image/video panel ─────────────────────────────────────────
        egui::CentralPanel::default().show(ctx, |ui| {
            let texture = if matches!(
                self.state,
                AppState::Playing | AppState::Paused | AppState::Ended
            ) {
                self.video_texture.as_ref().or(self.still_texture.as_ref())
            } else {
                self.still_texture.as_ref()
            };

            match texture {
                Some(tex) => image_view::show_image(ui, tex),
                None => {
                    ui.centered_and_justified(|ui| {
                        ui.label(
                            egui::RichText::new(
                                "Google Pixel の Motion Photo (.jpg) を開いてください\nファイルをここにドラッグ&ドロップすることもできます",
                            )
                            .size(16.0)
                            .color(egui::Color32::GRAY),
                        );
                    });
                }
            }
        });
    }
}
