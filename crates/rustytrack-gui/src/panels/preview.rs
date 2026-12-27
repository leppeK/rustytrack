//! Camera preview with blob overlays.

use eframe::egui::{self, Color32, Stroke, pos2, vec2};
use rt_pipeline::PreviewFrame;
use rt_pipeline::profile::InputConfig;

use crate::backend::Backend;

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

    pub fn show(&mut self, ui: &mut egui::Ui, backend: &dyn Backend, input: &InputConfig) {
        let InputConfig::Point { tracker, .. } = input else {
            return;
        };
        let Some(handle) = backend.preview() else {
            ui.weak(if backend.is_running() {
                "No camera preview for the running input."
            } else {
                "Start tracking to see the camera preview."
            });
            return;
        };
        handle.copy_into(&mut self.frame);
        let f = &self.frame;
        if f.counter == 0 || f.width == 0 || f.height == 0 {
            ui.weak("Waiting for the camera…");
            return;
        }

        ui.checkbox(&mut self.thresholded, "Thresholded view");
        // The slider value, so tuning is visible before restarting.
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

        let scale = ui.available_width().min(480.0) / f.width as f32;
        let size = vec2(f.width as f32, f.height as f32) * scale;
        let response = ui.add(egui::Image::new((texture.id(), size)));
        let painter = ui.painter_at(response.rect);
        let origin = response.rect.min;
        // Point coordinates are pixel centres.
        let at =
            |x: f64, y: f64| origin + pos2((x + 0.5) as f32, (y + 0.5) as f32).to_vec2() * scale;
        let blob_stroke = Stroke::new(1.5_f32, Color32::from_rgb(60, 200, 90));
        for b in &f.blobs {
            painter.circle_stroke(at(b.x, b.y), 7.0, blob_stroke);
        }
        for (p, label) in f.model.iter().flatten().zip(f.labels) {
            painter.text(
                at(p.x, p.y) + vec2(9.0, 0.0),
                egui::Align2::LEFT_CENTER,
                label,
                egui::FontId::proportional(13.0),
                Color32::YELLOW,
            );
        }
        let s = &f.stats;
        let mut line = format!("Points: {}", s.points_seen);
        if s.tracking {
            line += &format!(" · confidence: {:.0}%", s.confidence * 100.0);
        }
        if let Some(rms) = s.rms_px {
            line += &format!(" · reprojection RMS: {rms:.2} px");
        }
        if let Some(exposure) = s.exposure {
            line += &format!(" · exposure: {exposure} (auto: {})", s.ae.label());
        }
        ui.label(line);
        for hint in s.hints() {
            ui.colored_label(ui.visuals().warn_fg_color, hint);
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
