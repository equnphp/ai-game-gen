//! 内置图案和项目图片共用纹理、缩放及切片路径，不接受 URL 或模型提供的文件路径。
use super::*;
use gameplay::hud::pages::{Artwork, Fit, Skin};
#[path = "play_skin_geometry.rs"]
mod geometry;

#[derive(Default)]
pub(super) struct Bank(Vec<(Artwork, Option<egui::TextureHandle>)>);
impl Bank {
    fn get(&mut self, u: &Ui, book: &Book, art: &Artwork) -> Option<egui::TextureId> {
        if let Some(n) = self.0.iter().position(|(a, _)| a == art) {
            let entry = self.0.remove(n);
            self.0.push(entry);
        } else {
            let image = match art {
                Artwork::Png { hash, pixels } => book.ui_png(hash, *pixels).ok(),
                _ => Some(icon(art)),
            };
            if self.0.len() >= 12 {
                self.0.remove(0);
            }
            self.0.push((
                art.clone(),
                image.map(|img| {
                    u.ctx()
                        .load_texture("game-hud", img, egui::TextureOptions::LINEAR)
                }),
            ));
        }
        self.0.last()?.1.as_ref().map(|h| h.id())
    }
}
// 64 像素模板由透明度遮罩与高光构成，颜色由当前作品的强调色确定。
fn icon(art: &Artwork) -> egui::ColorImage {
    let mut pixels = Vec::with_capacity(4096);
    for y in 0..64 {
        for x in 0..64 {
            let (a, b) = ((x as f32 - 31.5) / 32., (31.5 - y as f32) / 32.);
            let d = a.hypot(b);
            let alpha = match art {
                Artwork::Frame => {
                    let edge = (a.abs() - 0.66).max(0.).hypot((b.abs() - 0.66).max(0.));
                    if edge > 0.33 {
                        0
                    } else if edge > 0.26 || (0.16..0.19).contains(&edge) {
                        245
                    } else {
                        44
                    }
                }
                Artwork::Badge => {
                    if d < 0.56 || (0.65..0.75).contains(&d) || a.abs() + b.abs() < 0.93 {
                        255
                    } else {
                        0
                    }
                }
                Artwork::Star => {
                    let phase = (a.atan2(b) * 5.).cos();
                    if d < 0.65 + 0.25 * phase { 255 } else { 0 }
                }
                Artwork::Heart => {
                    let x = a * 1.26;
                    let y = b * 1.39 + 0.2;
                    if (x * x + y * y - 1.).powi(3) <= x * x * y.powi(3) {
                        255
                    } else {
                        0
                    }
                }
                Artwork::Png { .. } => 0,
            };
            pixels.push(Color32::from_rgba_unmultiplied(255, 255, 255, alpha));
        }
    }
    egui::ColorImage::new([64, 64], pixels)
}
pub(super) fn draw(u: &Ui, r: Rect, skin: &Skin, live: Option<&Panel>, tint: Color32, i: usize) {
    if !u.is_rect_visible(r) {
        return;
    }
    let Some(id) = live.and_then(|p| p.interface.art.borrow_mut().get(u, &p.book, &skin.art))
    else {
        center(u, r, tr(i, "missingPng"), 12., true, tint);
        return;
    };
    let color = if matches!(skin.art, Artwork::Png { .. }) {
        Color32::WHITE
    } else {
        tint
    };
    let draw = |(dst, uv)| {
        u.painter().image(id, dst, uv, color);
    };
    let pixels = skin.art.pixels();
    match skin.fit {
        Fit::Stretch => draw((r, rect(0., 0., 1., 1.))),
        Fit::Contain | Fit::Cover => {
            if let Some(pair) = geometry::fitted(r, pixels, skin.fit == Fit::Cover) {
                draw(pair)
            }
        }
        Fit::Nine => {
            if let Some(b) = skin.border {
                for pair in geometry::slices(r, pixels, b) {
                    draw(pair)
                }
            }
        }
    }
}
