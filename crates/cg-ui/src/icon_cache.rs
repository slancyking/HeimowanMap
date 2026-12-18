use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[derive(Default)]
pub struct GatheringIconCache {
    textures: HashMap<PathBuf, Option<TextureHandle>>,
}

impl GatheringIconCache {
    pub fn texture(&mut self, ctx: &egui::Context, path: &Path) -> Option<&TextureHandle> {
        if !self.textures.contains_key(path) {
            let texture = std::fs::read(path)
                .ok()
                .and_then(|bytes| decode_icon(&bytes))
                .map(|image| {
                    ctx.load_texture(
                        format!("gathering-icon-{}", path.display()),
                        image,
                        TextureOptions::LINEAR,
                    )
                });
            self.textures.insert(path.to_path_buf(), texture);
        }
        self.textures.get(path).and_then(Option::as_ref)
    }
}

fn decode_icon(bytes: &[u8]) -> Option<ColorImage> {
    let image = image::load_from_memory(bytes).ok()?.to_rgba8();
    let resized = image::imageops::resize(&image, 32, 32, image::imageops::FilterType::Triangle);
    Some(ColorImage::from_rgba_unmultiplied(
        [resized.width() as usize, resized.height() as usize],
        resized.as_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, Rgba, RgbaImage};
    use std::io::Cursor;

    #[test]
    fn local_png_is_decoded_and_scaled_for_a_map_icon() {
        let source = RgbaImage::from_pixel(16, 16, Rgba([190, 110, 62, 255]));
        let mut encoded = Cursor::new(Vec::new());
        source
            .write_to(&mut encoded, ImageFormat::Png)
            .expect("test PNG encodes");
        let decoded = decode_icon(encoded.get_ref()).expect("test PNG decodes");
        assert_eq!(decoded.size, [32, 32]);
        assert_eq!(
            decoded.pixels[0],
            egui::Color32::from_rgba_unmultiplied(190, 110, 62, 255)
        );
    }

    #[test]
    fn corrupt_image_is_reported_as_missing_instead_of_panicking() {
        assert!(decode_icon(b"not an image").is_none());
    }
}
