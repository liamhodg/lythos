use crate::{LythosApp, toast::Toast};
use serde_json::json;

const OFFER_SIDE: u32 = 4000;

pub(crate) struct Large {
    bytes: Vec<u8>,
    name: String,
}

impl Large {
    fn describe(&self) -> String {
        let mb = self.bytes.len() as f64 / 1_048_576.0;
        match lythos_model::image_size(&self.bytes) {
            Some((w, h)) => format!("{mb:.1} MB, {w} × {h} px"),
            None => format!("{mb:.1} MB"),
        }
    }
}

impl LythosApp {
    /// Paste a picture from the system clipboard as a free picture. False if there is none.
    pub fn paste_picture(&mut self) -> bool {
        let Some(get) = self.services.clipboard_image.as_mut() else {
            return false;
        };
        let Some(png) = get() else { return false };
        self.insert_picture_bytes(png, "pasted.png".to_owned());
        true
    }

    pub fn insert_picture_file(&mut self) {
        let Some(pick) = self.services.pick_picture.as_mut() else {
            return;
        };
        if let Some(p) = pick() {
            self.insert_picture_path(&p);
        }
    }

    pub fn insert_picture_path(&mut self, p: &std::path::Path) {
        let path = p.to_string_lossy().into_owned();
        match lythos_engine::io::read_file(&path) {
            Ok(bytes) => {
                let name =
                    p.file_name().map_or_else(|| "picture".to_owned(), |n| n.to_string_lossy().into_owned());
                self.insert_picture_bytes(bytes, name);
            }
            Err(e) => self.toast = Some(Toast::error(e)),
        }
    }

    pub fn insert_picture_bytes(&mut self, bytes: Vec<u8>, name: String) {
        if is_large(&bytes) {
            self.interaction.picture = Some(Large { bytes, name });
        } else {
            self.insert_image(&bytes, &name, false);
        }
    }

    fn insert_image(&mut self, bytes: &[u8], name: &str, as_is: bool) {
        let base64 = lythos_engine::cmd::base64_encode(bytes);
        self.run("insert.picture", json!({ "base64": base64, "name": name, "as_is": as_is }));
    }

    pub(crate) fn picture_dialog(&mut self, ctx: &egui::Context) {
        let Some(big) = self.interaction.picture.take() else { return };
        let mut done = false;
        egui::Window::new("Large picture")
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                ui.label(format!("{} is {}.", big.name, big.describe()));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Shrink to 4000 px").clicked() {
                        if let Some(jpg) = downscale(&big.bytes) {
                            let stem = big.name.rsplit_once('.').map_or(big.name.as_str(), |(a, _)| a);
                            self.insert_image(&jpg, &format!("{stem}.jpg"), false);
                        } else {
                            self.toast = Some(Toast::error(
                                "This kind of picture cannot be shrunk here. Insert it as it is, or shrink it first.",
                            ));
                        }
                        done = true;
                    }
                    if ui.button("Insert as it is").clicked() {
                        self.insert_image(&big.bytes, &big.name, true);
                        done = true;
                    }
                    done |= ui.button("Cancel").clicked();
                });
            });
        if !done {
            self.interaction.picture = Some(big);
        }
    }
}

pub(crate) fn is_extension(ext: &str) -> bool {
    ["png", "jpg", "jpeg", "gif", "webp"].iter().any(|name| ext.eq_ignore_ascii_case(name))
}

pub fn is_large(bytes: &[u8]) -> bool {
    lythos_engine::cmd::layout::large_picture(bytes.len(), lythos_model::image_size(bytes))
}

/// Pixels as 8-bit RGB, width, height, from a PNG or JPEG.
pub(crate) fn decode(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().ok()?;
        let mut buf = vec![0; reader.output_buffer_size()];
        let info = reader.next_frame(&mut buf).ok()?;
        let (w, h) = (info.width as usize, info.height as usize);
        let data = &buf[..info.buffer_size()];
        let over_white = |c: u8, a: u8| ((u16::from(c) * u16::from(a) + 255 * (255 - u16::from(a))) / 255) as u8;
        let rgb: Vec<u8> = match info.color_type {
            png::ColorType::Rgb => data.to_vec(),
            png::ColorType::Rgba => data
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [over_white(p[0], p[3]), over_white(p[1], p[3]), over_white(p[2], p[3])])
                .collect(),
            png::ColorType::Grayscale => data.iter().flat_map(|g| [*g, *g, *g]).collect(),
            png::ColorType::GrayscaleAlpha => data
                .as_chunks::<2>()
                .0
                .iter()
                .flat_map(|p| {
                    let g = over_white(p[0], p[1]);
                    [g, g, g]
                })
                .collect(),
            png::ColorType::Indexed => return None,
        };
        return Some((rgb, w, h));
    }
    decode_jpeg(bytes)
}

pub(crate) fn decode_jpeg(bytes: &[u8]) -> Option<(Vec<u8>, usize, usize)> {
    let mut d = zune_jpeg::JpegDecoder::new(std::io::Cursor::new(bytes));
    let rgb = d.decode().ok()?;
    let info = d.info()?;
    let (w, h) = (usize::from(info.width), usize::from(info.height));
    (rgb.len() >= w * h * 3).then_some((rgb, w, h))
}

/// The picture shrunk so its long side is 4000 px, as JPEG at quality 90. `None` for a format
/// that cannot be read here (GIF, WebP) or a picture that is not larger than that.
pub fn downscale(bytes: &[u8]) -> Option<Vec<u8>> {
    let (rgb, w, h) = decode(bytes)?;
    let long = w.max(h) as f64;
    let scale = (f64::from(OFFER_SIDE) / long).min(1.0);
    let (nw, nh) = (((w as f64 * scale).round() as usize).max(1), ((h as f64 * scale).round() as usize).max(1));
    let mut out = vec![0u8; nw * nh * 3];
    for y in 0..nh {
        let (y0, y1) = (y * h / nh, ((y + 1) * h / nh).max(y * h / nh + 1).min(h));
        for x in 0..nw {
            let (x0, x1) = (x * w / nw, ((x + 1) * w / nw).max(x * w / nw + 1).min(w));
            let mut acc = [0u32; 3];
            for yy in y0..y1 {
                for xx in x0..x1 {
                    let i = (yy * w + xx) * 3;
                    acc[0] += u32::from(rgb[i]);
                    acc[1] += u32::from(rgb[i + 1]);
                    acc[2] += u32::from(rgb[i + 2]);
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            let o = (y * nw + x) * 3;
            out[o] = (acc[0] / n) as u8;
            out[o + 1] = (acc[1] / n) as u8;
            out[o + 2] = (acc[2] / n) as u8;
        }
    }
    encode_jpeg(&out, [nw, nh], 90)
}

pub(crate) fn encode_jpeg(rgb: &[u8], [w, h]: [usize; 2], quality: u8) -> Option<Vec<u8>> {
    let mut jpg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpg, quality)
        .encode(rgb, u16::try_from(w).ok()?, u16::try_from(h).ok()?, jpeg_encoder::ColorType::Rgb)
        .ok()?;
    Some(jpg)
}

pub(crate) fn write_png(
    out: impl std::io::Write,
    w: u32,
    h: u32,
    color: png::ColorType,
    pixels: &[u8],
) -> Result<(), png::EncodingError> {
    let mut enc = png::Encoder::new(out, w, h);
    enc.set_color(color);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header()?;
    writer.write_image_data(pixels)?;
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png_of(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgb);
        enc.set_depth(png::BitDepth::Eight);
        let data: Vec<u8> = (0..w * h).flat_map(|i| [(i % 251) as u8, 40, 200]).collect();
        enc.write_header().unwrap().write_image_data(&data).unwrap();
        out
    }

    #[test]
    fn a_picture_over_8000_px_is_large_and_a_normal_one_is_not() {
        assert!(is_large(&png_of(8001, 4)));
        assert!(!is_large(&png_of(800, 400)));
    }

    #[test]
    fn downscaling_gives_a_jpeg_with_a_4000_px_long_side_and_the_same_proportions() {
        let big = png_of(8400, 210);
        let small = downscale(&big).unwrap();
        assert!(small.starts_with(&[0xFF, 0xD8]), "a JPEG");
        assert_eq!(lythos_model::image_size(&small), Some((4000, 100)));
        assert!(small.len() < big.len());
    }

    #[test]
    fn a_picture_already_small_keeps_its_size() {
        assert_eq!(lythos_model::image_size(&downscale(&png_of(300, 200)).unwrap()), Some((300, 200)));
    }
}
