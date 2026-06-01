use egui::Ui;

fn format_time(secs: f64) -> String {
    let total = secs as u64;
    let m = total / 60;
    let s = total % 60;
    format!("{:02}:{:02}", m, s)
}

pub struct ControlsResponse {
    pub play_pause_clicked: bool,
    pub seek_target: Option<f64>,
}

pub fn show_controls(
    ui: &mut Ui,
    is_playing: bool,
    pos: &mut f64,
    duration: f64,
    enabled: bool,
) -> ControlsResponse {
    let mut play_pause_clicked = false;
    let mut seek_target = None;

    ui.add_enabled_ui(enabled, |ui| {
        ui.horizontal(|ui| {
            let label = if is_playing { "⏸" } else { "▶" };
            if ui.button(egui::RichText::new(label).size(18.0)).clicked() {
                play_pause_clicked = true;
            }

            ui.spacing_mut().slider_width = ui.available_width() - 120.0;
            let slider = egui::Slider::new(pos, 0.0..=duration.max(1.0))
                .show_value(false)
                .trailing_fill(true);
            if ui.add(slider).changed() {
                seek_target = Some(*pos);
            }

            ui.label(format!(
                "{} / {}",
                format_time(*pos),
                format_time(duration)
            ));
        });
    });

    ControlsResponse {
        play_pause_clicked,
        seek_target,
    }
}
