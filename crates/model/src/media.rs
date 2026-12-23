//! Pictures a deck holds under `media/`: reading an image's size without
//! decoding it, and naming the archive member a new one is stored as.

/// Width and height in pixels of a PNG, JPEG, GIF or WebP, read from the header.
pub fn image_size(b: &[u8]) -> Option<(u32, u32)> {
    if b.len() >= 24 && b.starts_with(b"\x89PNG\r\n\x1a\n") && &b[12..16] == b"IHDR" {
        return Some((u32::from_be_bytes(b[16..20].try_into().ok()?), u32::from_be_bytes(b[20..24].try_into().ok()?)));
    }
    if b.len() >= 10 && (b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) {
        return Some((u32::from(u16::from_le_bytes([b[6], b[7]])), u32::from(u16::from_le_bytes([b[8], b[9]]))));
    }
    if b.len() >= 30 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        return match &b[12..16] {
            b"VP8X" => Some((1 + u32::from_le_bytes([b[24], b[25], b[26], 0]), 1 + u32::from_le_bytes([b[27], b[28], b[29], 0]))),
            b"VP8 " if b.len() >= 30 => {
                Some((u32::from(u16::from_le_bytes([b[26], b[27]]) & 0x3FFF), u32::from(u16::from_le_bytes([b[28], b[29]]) & 0x3FFF)))
            }
            b"VP8L" if b.len() >= 25 && b[20] == 0x2F => {
                let bits = u32::from_le_bytes([b[21], b[22], b[23], b[24]]);
                Some(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
            }
            _ => None,
        };
    }
    if b.len() > 4 && b[0] == 0xFF && b[1] == 0xD8 {
        let mut i = 2;
        while i + 9 < b.len() {
            if b[i] != 0xFF {
                i += 1;
                continue;
            }
            let m = b[i + 1];
            if m == 0xFF {
                i += 1;
                continue;
            }
            if (0xD0..=0xD9).contains(&m) || m == 0x01 {
                i += 2;
                continue;
            }
            let len = usize::from(u16::from_be_bytes([b[i + 2], b[i + 3]]));
            if (0xC0..=0xCF).contains(&m) && !matches!(m, 0xC4 | 0xC8 | 0xCC) {
                return Some((u32::from(u16::from_be_bytes([b[i + 7], b[i + 8]])), u32::from(u16::from_be_bytes([b[i + 5], b[i + 6]]))));
            }
            i += 2 + len;
        }
    }
    None
}

/// The file extension a picture's bytes call for, from its signature.
pub fn image_ext(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("png")
    } else if b.starts_with(&[0xFF, 0xD8]) {
        Some("jpg")
    } else if b.starts_with(b"GIF8") {
        Some("gif")
    } else if b.len() > 12 && b.starts_with(b"RIFF") && &b[8..12] == b"WEBP" {
        Some("webp")
    } else {
        None
    }
}

/// `media/<name>` for a new picture: a safe lower-case name, unique among existing members.
pub fn media_path(wanted: &str, ext: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem = wanted.rsplit('/').next().unwrap_or(wanted);
    let stem = stem.rsplit_once('.').map_or(stem, |(s, _)| s);
    let mut clean: String = stem
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else if c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    clean = clean.trim_matches('-').to_owned();
    if clean.is_empty() {
        clean = "picture".into();
    }
    let first = format!("media/{clean}.{ext}");
    if !taken(&first) {
        return first;
    }
    (2..).map(|n| format!("media/{clean}-{n}.{ext}")).find(|p| !taken(p)).unwrap_or(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        v.extend(w.to_be_bytes());
        v.extend(h.to_be_bytes());
        v.extend([8, 6, 0, 0, 0]);
        v
    }

    #[test]
    fn sizes_are_read_from_headers() {
        assert_eq!(image_size(&png(640, 480)), Some((640, 480)));
        let mut gif = b"GIF89a".to_vec();
        gif.extend([0x20, 0x01, 0x10, 0x00]);
        assert_eq!(image_size(&gif), Some((288, 16)));
        // A JPEG with an APP0 segment before its SOF0.
        let mut jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10];
        jpg.extend([0u8; 14]);
        jpg.extend([0xFF, 0xC0, 0x00, 0x11, 0x08, 0x01, 0xE0, 0x02, 0x80]);
        jpg.extend([0u8; 12]);
        assert_eq!(image_size(&jpg), Some((640, 480)));
        assert_eq!(image_size(b"not an image"), None);
        assert_eq!(image_size(&[]), None);
    }

    #[test]
    fn webp_variants_are_read() {
        let mut w = b"RIFF\0\0\0\0WEBPVP8X".to_vec();
        w.extend([10, 0, 0, 0, 0, 0, 0, 0]);
        w.extend([0x7F, 0x02, 0x00, 0xDF, 0x01, 0x00]);
        w.extend([0u8; 4]);
        assert_eq!(image_size(&w), Some((640, 480)));
    }

    #[test]
    fn extensions_follow_the_signature_not_the_name() {
        assert_eq!(image_ext(&png(1, 1)), Some("png"));
        assert_eq!(image_ext(&[0xFF, 0xD8, 0xFF]), Some("jpg"));
        assert_eq!(image_ext(b"hello"), None);
    }

    #[test]
    fn media_names_are_safe_and_unique() {
        let none = |_: &str| false;
        assert_eq!(media_path("Spectrum Plot (final).PNG", "png", none), "media/spectrum-plot--final.png");
        assert_eq!(media_path("../../etc/passwd", "png", none), "media/passwd.png");
        assert_eq!(media_path("", "png", none), "media/picture.png");
        assert_eq!(media_path("é.png", "png", none), "media/picture.png");
        let taken = |p: &str| p == "media/a.png" || p == "media/a-2.png";
        assert_eq!(media_path("a.png", "png", taken), "media/a-3.png");
    }
}
