//! Pictures of a changed or opened image file: captions, a checkerboard behind each picture,
//! and the side by side or stacked layout of the diff view.
use egui::{Color32, RichText, TextureHandle, TextureOptions, WidgetInfo, WidgetType};

use crate::worker::{
    PreparedDocument,
    image::{ComparisonImages, ImageContent, LoadedImage},
};

const CHECKER_CELL: f32 = 8.0;
/// Room kept below the heading and caption, so one picture fits the panel without scrolling.
const CHROME_HEIGHT: f32 = 64.0;
/// A lone file has only its caption, and the same gap as the trailing one stays above it.
const LONE_CHROME_HEIGHT: f32 = 36.0;
const MIN_PICTURE_HEIGHT: f32 = 120.0;
/// Narrower columns would make a picture too small to judge; the layout stacks instead.
const MIN_COLUMN_WIDTH: f32 = 220.0;

/// Show the pictures of every comparison that has some, in a scroll area of its own. When text
/// rows follow, `share_with_rows` keeps this area to half the panel.
pub(crate) fn show(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash,
    document: &PreparedDocument,
    unified: bool,
    share_with_rows: bool,
) {
    let height = ui.available_height();
    let max_height = if share_with_rows {
        height * 0.5
    } else {
        height
    };
    let chrome = if document.is_document {
        LONE_CHROME_HEIGHT
    } else {
        CHROME_HEIGHT
    };
    let picture_height = (max_height - chrome).max(MIN_PICTURE_HEIGHT);
    let mut output = egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(max_height)
        .auto_shrink([false, share_with_rows])
        .show(ui, |ui| {
            if document.is_document {
                let content = document
                    .images
                    .first()
                    .and_then(|images| images.after.as_ref());
                ui.add_space(space_above(ui, content, max_height, picture_height));
            }
            for (index, images) in document.images.iter().enumerate() {
                if images.is_empty() {
                    continue;
                }
                if !document.is_document {
                    let label = &document.document.comparisons[index].label;
                    let color = crate::theme::active(ui.ctx()).app_theme().header;
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new(label).strong().color(color));
                    });
                }
                comparison(ui, images, unified, picture_height);
                ui.add_space(8.0);
            }
        });
    super::autoscroll::apply(ui, &mut output);
}

/// Show the picture of an SVG file, as a picture file opened by itself is shown.
pub(crate) fn show_single(ui: &mut egui::Ui, id: impl std::hash::Hash, content: &ImageContent) {
    let panel_height = ui.available_height();
    let height = (panel_height - LONE_CHROME_HEIGHT).max(MIN_PICTURE_HEIGHT);
    let mut output = egui::ScrollArea::vertical()
        .id_salt(id)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(space_above(ui, Some(content), panel_height, height));
            item(ui, None, content, height);
        });
    super::autoscroll::apply(ui, &mut output);
}

/// The gap that centers a lone picture and its caption in the panel.
fn space_above(
    ui: &egui::Ui,
    content: Option<&ImageContent>,
    panel_height: f32,
    picture_height: f32,
) -> f32 {
    let Some(ImageContent::Loaded(image)) = content else {
        return 0.0;
    };
    let picture = display_size(image, ui.available_width(), picture_height).y;
    ((panel_height - LONE_CHROME_HEIGHT - picture) / 2.0).max(0.0)
}

fn comparison(ui: &mut egui::Ui, images: &ComparisonImages, unified: bool, height: f32) {
    let role = |name| (!images.single).then_some(name);
    let wide = ui.available_width() >= 2.0 * MIN_COLUMN_WIDTH + ui.spacing().item_spacing.x;
    match (&images.before, &images.after) {
        (Some(before), Some(after)) if !unified && wide => {
            ui.columns(2, |columns| {
                item(&mut columns[0], role("Before"), before, height);
                item(&mut columns[1], role("After"), after, height);
            });
        }
        (before, after) => {
            for (name, content) in [("Before", before), ("After", after)] {
                if let Some(content) = content {
                    item(ui, role(name), content, height);
                }
            }
        }
    }
}

/// One caption and its picture, centered in the column.
fn item(ui: &mut egui::Ui, role: Option<&str>, content: &ImageContent, height: f32) {
    ui.vertical_centered(|ui| match content {
        ImageContent::Loaded(image) => {
            let caption = join_caption(role, &facts(image));
            ui.label(&caption);
            picture(ui, image, &caption, height);
        }
        ImageContent::Message(message) => {
            let text = join_caption(role, message);
            ui.colored_label(ui.visuals().warn_fg_color, text);
        }
    });
}

fn join_caption(role: Option<&str>, rest: &str) -> String {
    role.map_or_else(|| rest.to_owned(), |role| format!("{role} · {rest}"))
}

fn facts(image: &LoadedImage) -> String {
    format!(
        "{} × {} · {}",
        image.width,
        image.height,
        byte_size(image.bytes)
    )
}

fn byte_size(bytes: usize) -> String {
    let kilobytes = bytes as f64 / 1024.0;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if kilobytes < 1024.0 {
        format!("{kilobytes:.1} KB")
    } else {
        format!("{:.1} MB", kilobytes / 1024.0)
    }
}

/// Fit inside the column and the panel height, never above the picture's own size.
fn display_size(image: &LoadedImage, width: f32, height: f32) -> egui::Vec2 {
    let (w, h) = (image.width.max(1) as f32, image.height.max(1) as f32);
    let scale = (width / w).min(height / h).min(1.0);
    egui::vec2((w * scale).max(1.0), (h * scale).max(1.0))
}

fn picture(ui: &mut egui::Ui, image: &LoadedImage, label: &str, height: f32) {
    let size = display_size(image, ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    if ui.is_rect_visible(rect) {
        let checker = checker(ui);
        let cells = rect.size() / (2.0 * CHECKER_CELL);
        let unit = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(cells.x, cells.y));
        ui.painter().image(checker.id(), rect, unit, Color32::WHITE);
        let full = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
        ui.painter()
            .image(image.texture.id(), rect, full, Color32::WHITE);
    }
    response
        .widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, format!("Image: {label}")));
}

/// A repeating 2x2 texture in two neutral grays taken from the panel color, so the board reads
/// as part of the theme and shows transparency in both light and dark themes.
fn checker(ui: &egui::Ui) -> TextureHandle {
    let panel = ui.visuals().panel_fill;
    let gray =
        ((u32::from(panel.r()) * 299 + u32::from(panel.g()) * 587 + u32::from(panel.b()) * 114)
            / 1000) as u8;
    let (first, second) = if gray < 128 {
        (gray.saturating_add(12), gray.saturating_add(28))
    } else {
        (gray.saturating_sub(12), gray.saturating_sub(28))
    };
    let id = egui::Id::new(("image-checkerboard", first, second));
    if let Some(texture) = ui.data(|data| data.get_temp::<TextureHandle>(id)) {
        return texture;
    }
    let (a, b) = (Color32::from_gray(first), Color32::from_gray(second));
    let pixels = egui::ColorImage::new([2, 2], vec![a, b, b, a]);
    let texture =
        ui.ctx()
            .load_texture("image-checkerboard", pixels, TextureOptions::NEAREST_REPEAT);
    ui.data_mut(|data| data.insert_temp(id, texture.clone()));
    texture
}
