use egui::{TextureHandle, TextureOptions, Ui};

/// Display a texture centered and scaled to fill the available area while
/// preserving the aspect ratio.
pub fn show_image(ui: &mut Ui, texture: &TextureHandle) {
    let avail = ui.available_size();
    let tex_size = texture.size_vec2();

    if tex_size.x <= 0.0 || tex_size.y <= 0.0 {
        return;
    }

    let scale = (avail.x / tex_size.x).min(avail.y / tex_size.y);
    let display_size = tex_size * scale;

    // Center the image in the available space
    let offset = (avail - display_size) * 0.5;
    let cursor = ui.cursor();
    let rect = egui::Rect::from_min_size(
        cursor.min + offset,
        display_size,
    );

    ui.allocate_rect(rect, egui::Sense::hover());
    ui.painter().image(
        texture.id(),
        rect,
        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

pub fn load_jpeg_texture(
    ctx: &egui::Context,
    name: &str,
    jpeg_bytes: &[u8],
) -> Option<TextureHandle> {
    let img = image::load_from_memory(jpeg_bytes).ok()?.to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    let color_image = egui::ColorImage::from_rgba_unmultiplied(size, img.as_raw());
    Some(ctx.load_texture(name, color_image, TextureOptions::LINEAR))
}
