//! Camera preview with blob overlays, drawn into a box of fixed size.

use eframe::egui::{self, Color32, FontId, Rect, Sense, Stroke, pos2, vec2};
use rt_pipeline::PreviewFrame;
use rt_pipeline::profile::InputConfig;
use rt_tracker_pt::Stats;

use crate::backend::Backend;
use crate::theme;

#[derive(Default)]
pub struct PreviewView {
    frame: PreviewFrame,
    texture: Option<egui::TextureHandle>,
    thresholded: bool,
    /// Frame counter and threshold the texture was built from.
    shown: (u64, Option<u8>),
}

/// Grey levels as shown: unchanged, or black and white at `threshold` the way
/// the blob detector sees them (foreground is strictly brighter).
fn shade(luma: u8, threshold: Option<u8>) -> u8 {
    match threshold {
        Some(t) if luma > t => 255,
        Some(_) => 0,
        None => luma,
    }
}

impl PreviewView {
    /// Forgets the last picture, e.g. when tracking restarts.
    pub fn clear(&mut self) {
        self.frame = PreviewFrame::default();
        self.texture = None;
        self.shown = (0, None);
    }

    /// Fetches the newest frame; call once per update so that [`Self::stats`]
    /// stays current on every page.
    pub fn poll(&mut self, backend: &dyn Backend) {
        match backend.preview() {
            Some(handle) => {
                handle.copy_into(&mut self.frame);
            }
            None => self.clear(),
        }
    }

    pub fn stats(&self) -> Option<Stats> {
        (self.frame.counter > 0).then_some(self.frame.stats)
    }

    /// The preview card, its picture area `height` tall.
    pub fn show(&mut self, ui: &mut egui::Ui, running: bool, input: &InputConfig, height: f32) {
        let mut thresholded = self.thresholded;
        theme::card_with(
            ui,
            "Camera",
            |ui| {
                ui.checkbox(&mut thresholded, "Threshold view")
                    .on_hover_text("Black and white, the way the LED detector sees the picture");
            },
            |ui| self.picture(ui, running, input, height),
        );
        self.thresholded = thresholded;
    }

    fn picture(&mut self, ui: &mut egui::Ui, running: bool, input: &InputConfig, height: f32) {
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        ui.painter()
            .rect_filled(area, 8.0, ui.visuals().extreme_bg_color);
        let message = |ui: &egui::Ui, text: &str| {
            ui.painter().text(
                area.center(),
                egui::Align2::CENTER_CENTER,
                text,
                FontId::proportional(14.0),
                ui.visuals().weak_text_color(),
            );
        };
        let InputConfig::Point { tracker, .. } = input else {
            message(ui, "No camera: the input is UDP");
            return;
        };
        let f = &self.frame;
        if f.counter == 0 || f.width == 0 || f.height == 0 {
            message(
                ui,
                if running {
                    "Waiting for the camera…"
                } else {
                    "📷  Press Start to see the camera"
                },
            );
            return;
        }

        // The slider value, so tuning is visible while stopped too.
        let threshold = self.thresholded.then_some(tracker.blob.threshold);
        let key = (f.counter, threshold);
        if self.texture.is_none() || self.shown != key {
            let image = egui::ColorImage::new(
                [f.width as usize, f.height as usize],
                f.gray
                    .iter()
                    .map(|&l| Color32::from_gray(shade(l, threshold)))
                    .collect(),
            );
            match &mut self.texture {
                Some(t) => t.set(image, egui::TextureOptions::NEAREST),
                None => {
                    self.texture = Some(ui.ctx().load_texture(
                        "preview",
                        image,
                        egui::TextureOptions::NEAREST,
                    ));
                }
            }
            self.shown = key;
        }
        let Some(texture) = &self.texture else {
            return;
        };

        let scale = (area.width() / f.width as f32).min(area.height() / f.height as f32);
        let size = vec2(f.width as f32, f.height as f32) * scale;
        let rect = Rect::from_center_size(area.center(), size);
        let painter = ui.painter_at(area);
        let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        painter.image(texture.id(), rect, uv, Color32::WHITE);
        // Point coordinates are pixel centres.
        let at = |x: f64, y: f64| rect.min + vec2((x + 0.5) as f32, (y + 0.5) as f32) * scale;
        let blob_stroke = Stroke::new(1.5_f32, theme::GOOD);
        for b in &f.blobs {
            painter.circle_stroke(at(b.x, b.y), 8.0, blob_stroke);
        }
        for (p, label) in f.model.iter().flatten().zip(f.labels) {
            painter.text(
                at(p.x, p.y) + vec2(11.0, 0.0),
                egui::Align2::LEFT_CENTER,
                label,
                FontId::proportional(13.0),
                Color32::YELLOW,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shading_matches_detector() {
        assert_eq!(shade(128, None), 128);
        assert_eq!(shade(128, Some(128)), 0);
        assert_eq!(shade(129, Some(128)), 255);
    }
}
