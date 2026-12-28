const MAX_BYTES: usize = 20 << 20;
const MAX_SIDE: u32 = 8000;
const OFFER_SIDE: u32 = 4000;

#[derive(Clone, Debug)]
pub struct Large {
    pub bytes: Vec<u8>,
    pub name: String,
}

impl Large {
    pub fn describe(&self) -> String {
        let mb = self.bytes.len() as f64 / 1_048_576.0;
        match lythos_model::image_size(&self.bytes) {
            Some((w, h)) => format!("{mb:.1} MB, {w} × {h} px"),
            None => format!("{mb:.1} MB"),
        }
    }
}

pub(crate) fn is_extension(ext: &str) -> bool {
    ["png", "jpg", "jpeg", "gif", "webp"].iter().any(|name| ext.eq_ignore_ascii_case(name))
}

pub fn is_large(bytes: &[u8]) -> bool {
    bytes.len() > MAX_BYTES || lythos_model::image_size(bytes).is_some_and(|(w, h)| w > MAX_SIDE || h > MAX_SIDE)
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
