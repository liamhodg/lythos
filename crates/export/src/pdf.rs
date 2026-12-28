use std::io::Write;

use pdf_writer::types::{SystemInfo, TextRenderingMode, UnicodeCmap};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, Str, TextStr};

/// One run of text at a place on the page, in the page image's pixels with the origin at the
/// top left.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    pub text: String,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// One shot: its picture as RGB bytes, and the text on it.
#[derive(Clone, Debug)]
pub struct Page {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
    pub runs: Vec<Run>,
    pub title: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Quality {
    Jpeg(u8),
    Lossless,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PageSize {
    Stage,
    A4,
    Letter,
}

#[derive(Clone, Debug)]
pub struct Options {
    pub quality: Quality,
    pub page_size: PageSize,
    pub text_layer: bool,
    pub bookmarks: bool,
    pub page_numbers: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            quality: Quality::Jpeg(90),
            page_size: PageSize::Stage,
            text_layer: true,
            bookmarks: true,
            page_numbers: false,
        }
    }
}

/// Keep printable ASCII literal. Each invisible font has 95 more printable
/// codes (0xa1..=0xff), mapped back to the original characters by ToUnicode.
#[derive(Default)]
struct Codes(Vec<char>);

impl Codes {
    fn encode(&mut self, c: char) -> Option<u8> {
        if c.is_control() {
            return Some(b' ');
        }
        if c.is_ascii() {
            return Some(c as u8);
        }
        let i = self.0.iter().position(|&ch| ch == c).unwrap_or(self.0.len());
        let code = 0xa1u8.checked_add(i as u8)?;
        if i == self.0.len() {
            self.0.push(c);
        }
        Some(code)
    }

    fn cmap(&self) -> Vec<u8> {
        let mut map = UnicodeCmap::new(
            Name(b"Lythos"),
            SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"UCS"), supplement: 0 },
        );
        for c in b' '..=b'~' {
            map.pair(c, c as char);
        }
        for (code, &ch) in (0xa1..=0xff).zip(&self.0) {
            map.pair(code, ch);
        }
        map.finish().to_vec()
    }
}

fn layout(p: &Page, size: PageSize) -> (f32, f32, f32, f32, f32, f32) {
    let (pw, ph) = match size {
        PageSize::Stage => (960.0_f32, 960.0 * p.height as f32 / p.width.max(1) as f32),
        PageSize::A4 => (841.89, 595.28),
        PageSize::Letter => (792.0, 612.0),
    };
    let k = (pw / p.width.max(1) as f32).min(ph / p.height.max(1) as f32);
    let (iw, ih) = (p.width as f32 * k, p.height as f32 * k);
    (pw, ph, (pw - iw) / 2.0, (ph - ih) / 2.0, iw, ih)
}

pub struct EncodedPage {
    page: Page,
    filter: Filter,
    data: Vec<u8>,
}

impl EncodedPage {
    pub fn image_bytes(&self) -> usize {
        self.data.len()
    }
}

pub fn encode(p: &Page, quality: Quality) -> Result<EncodedPage, String> {
    let pixels = u64::from(p.width) * u64::from(p.height);
    if p.width > i32::MAX as u32
        || p.height > i32::MAX as u32
        || pixels == 0
        || pixels.checked_mul(3) != Some(p.rgb.len() as u64)
    {
        return Err("Invalid RGB frame dimensions".into());
    }
    let (filter, data) = match quality {
        Quality::Jpeg(quality) => {
            let mut out = Vec::new();
            let enc = jpeg_encoder::Encoder::new(&mut out, quality);
            enc.encode(
                &p.rgb,
                p.width.try_into().map_err(|_| "JPEG width exceeds 65535")?,
                p.height.try_into().map_err(|_| "JPEG height exceeds 65535")?,
                jpeg_encoder::ColorType::Rgb,
            )
            .map_err(|e| e.to_string())?;
            (Filter::DctDecode, out)
        }
        Quality::Lossless => {
            let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            z.write_all(&p.rgb).map_err(|e| e.to_string())?;
            (Filter::FlateDecode, z.finish().map_err(|e| e.to_string())?)
        }
    };
    let page =
        Page { width: p.width, height: p.height, rgb: vec![], runs: p.runs.clone(), title: p.title.clone() };
    Ok(EncodedPage { page, filter, data })
}

pub fn build(pages: &[Page], opts: &Options) -> Result<Vec<u8>, String> {
    let mut encoded = Vec::new();
    let mut remaining = IMAGE_BUDGET;
    for (index, p) in pages.iter().enumerate() {
        let page = encode(p, opts.quality).map_err(|e| format!("Page {}. {e}", index + 1))?;
        remaining = remaining
            .checked_sub(page.image_bytes())
            .ok_or("PDF images exceed 512 MiB. Lower the resolution or JPEG quality.")?;
        encoded.push(page);
    }
    assemble(&encoded, opts)
}

/// Compressed images coexist with the final buffer. Reject an oversized job before allocating it.
pub const IMAGE_BUDGET: usize = 512 << 20;
pub fn assemble(encoded: &[EncodedPage], opts: &Options) -> Result<Vec<u8>, String> {
    if encoded.is_empty() {
        return Err("The PDF has no pages".into());
    }
    if encoded.len() > (i32::MAX as usize - 12) / 6 {
        return Err("Too many pages for PDF object numbers".into());
    }
    if encoded.iter().try_fold(IMAGE_BUDGET, |budget, page| budget.checked_sub(page.image_bytes())).is_none() {
        return Err("PDF images exceed 512 MiB. Lower the resolution or JPEG quality.".into());
    }
    let pages: Vec<_> = encoded.iter().map(|e| &e.page).collect();
    let mut pdf = Pdf::new();
    let (catalog, tree, font, outline) = (Ref::new(1), Ref::new(2), Ref::new(3), Ref::new(4));
    let page_ref = |i: usize| Ref::new(10 + 3 * i as i32);
    let content_ref = |i: usize| Ref::new(11 + 3 * i as i32);
    let image_ref = |i: usize| Ref::new(12 + 3 * i as i32);
    let item_ref = |i: usize| Ref::new(10 + 3 * pages.len() as i32 + i as i32);
    let mut next = Ref::new(10 + 4 * pages.len() as i32);
    let titled: Vec<usize> = if opts.bookmarks {
        (0..pages.len()).filter(|i| pages[*i].title.as_deref().is_some_and(|t| !t.trim().is_empty())).collect()
    } else {
        vec![]
    };
    {
        let mut c = pdf.catalog(catalog);
        c.pages(tree);
        if !titled.is_empty() {
            c.outlines(outline);
        }
    }
    pdf.pages(tree).kids((0..pages.len()).map(page_ref)).count(pages.len() as i32);
    pdf.type1_font(font).base_font(Name(b"Helvetica")).encoding_predefined(Name(b"WinAnsiEncoding"));
    for (i, p) in pages.iter().enumerate() {
        let (pw, ph, ix, iy, iw, ih) = layout(p, opts.page_size);
        let mut content = Content::new();
        content.save_state();
        content.transform([iw, 0.0, 0.0, ih, ix, iy]);
        content.x_object(Name(b"Im0"));
        content.restore_state();
        let scale = f64::from(iw) / f64::from(p.width.max(1));
        let mut maps = Vec::new();
        if opts.text_layer && !p.runs.is_empty() {
            content.save_state();
            content.begin_text();
            content.set_text_rendering_mode(TextRenderingMode::Invisible);
            let mut codes = Codes::default();
            let mut bytes = Vec::new();
            for r in &p.runs {
                let size = (r.h * scale).clamp(1.0, 200.0) as f32;
                // Squeeze or stretch the line so the selection box covers the words on the picture.
                let natural = r.text.chars().count() as f64 * f64::from(size) * 0.5;
                let tz =
                    if natural > 0.0 { (r.w * scale / natural * 100.0).clamp(10.0, 400.0) as f32 } else { 100.0 };
                content.set_horizontal_scaling(tz);
                let x = f64::from(ix) + r.x * scale;
                let y = f64::from(iy) + f64::from(ih) - (r.y + r.h * 0.8) * scale;
                content.set_text_matrix([1.0, 0.0, 0.0, 1.0, x as f32, y as f32]);
                let mut text = r.text.chars().peekable();
                while text.peek().is_some() {
                    bytes.clear();
                    while let Some(byte) = text.peek().and_then(|&c| codes.encode(c)) {
                        text.next();
                        bytes.push(byte);
                    }
                    if !bytes.is_empty() {
                        content.set_font(Name(format!("T{}", maps.len()).as_bytes()), size).show(Str(&bytes));
                    }
                    if text.peek().is_some() {
                        maps.push(std::mem::take(&mut codes));
                    }
                }
            }
            maps.push(codes);
            content.end_text();
            content.restore_state();
        }
        if opts.page_numbers {
            content.begin_text();
            content.set_font(Name(b"F1"), 9.0);
            content.set_fill_gray(0.35);
            content.set_text_matrix([1.0, 0.0, 0.0, 1.0, pw - 40.0, 14.0]);
            content.show(Str(format!("{}", i + 1).as_bytes()));
            content.end_text();
        }
        let fonts: Vec<_> = maps
            .into_iter()
            .map(|codes| {
                let (id, cmap) = (next.bump(), next.bump());
                pdf.type1_font(id)
                    .base_font(Name(b"Helvetica"))
                    .encoding_predefined(Name(b"WinAnsiEncoding"))
                    .to_unicode(cmap);
                pdf.stream(cmap, &codes.cmap());
                id
            })
            .collect();
        let mut page = pdf.page(page_ref(i));
        page.media_box(Rect::new(0.0, 0.0, pw, ph)).parent(tree).contents(content_ref(i));
        {
            let mut res = page.resources();
            res.x_objects().pair(Name(b"Im0"), image_ref(i));
            let mut names = res.fonts();
            names.pair(Name(b"F1"), font);
            for (n, id) in fonts.into_iter().enumerate() {
                names.pair(Name(format!("T{n}").as_bytes()), id);
            }
        }
        page.finish();
        pdf.stream(content_ref(i), &content.finish());
        let EncodedPage { filter, data, .. } = &encoded[i];
        let mut image = pdf.image_xobject(image_ref(i), data);
        image.filter(*filter);
        image.width(p.width as i32);
        image.height(p.height as i32);
        image.color_space().device_rgb();
        image.bits_per_component(8);
        image.finish();
    }
    if let (Some(first), Some(last)) = (titled.first(), titled.last()) {
        pdf.outline(outline).first(item_ref(*first)).last(item_ref(*last)).count(titled.len() as i32);
        for (n, &i) in titled.iter().enumerate() {
            let mut item = pdf.outline_item(item_ref(i));
            item.title(TextStr(pages[i].title.as_deref().unwrap_or("")));
            item.parent(outline);
            if n > 0 {
                item.prev(item_ref(titled[n - 1]));
            }
            if n + 1 < titled.len() {
                item.next(item_ref(titled[n + 1]));
            }
            item.dest().page(page_ref(i)).fit();
        }
    }
    Ok(pdf.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(title: &str, text: &str) -> Page {
        Page {
            width: 16,
            height: 9,
            rgb: vec![200; 16 * 9 * 3],
            runs: vec![Run { text: text.into(), x: 2.0, y: 2.0, w: 8.0, h: 2.0 }],
            title: Some(title.into()),
        }
    }

    #[test]
    fn invalid_pixels_cannot_produce_an_empty_image_stream() {
        let mut bad = page("Bad", "pixels");
        bad.rgb.pop();
        assert!(build(&[bad], &Options::default()).is_err());
        assert!(build(&[], &Options::default()).is_err());
    }

    #[test]
    fn one_page_per_shot_with_searchable_text_and_bookmarks() {
        let pdf = build(&[page("One", "Stieltjes transform"), page("Two", "Plain")], &Options::default()).unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert!(s.starts_with("%PDF-"));
        assert!(s.contains("/Count 2"));
        assert!(s.contains("(Stieltjes transform)"), "the text layer is in the page content");
        assert!(s.contains("/Outlines"), "bookmarks from the titles");
        assert!(s.contains("/DCTDecode"));
        assert!(
            s.matches("/Type /Page\n").count()
                + s.matches("/Type /Page ").count()
                + s.matches("/Type/Page\n").count()
                >= 2
        );
    }

    #[test]
    fn options_turn_layers_off_and_change_the_image_encoding() {
        let o = Options { text_layer: false, bookmarks: false, quality: Quality::Lossless, ..Options::default() };
        let pdf = build(&[page("One", "hidden words")], &o).unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert!(!s.contains("/ToUnicode"));
        assert!(!s.contains("hidden words") && !s.contains("/Outlines") && s.contains("/FlateDecode"));
    }

    #[test]
    fn a_page_keeps_its_shape_or_fits_a_paper_size() {
        let p = page("x", "y");
        let (w, h, ..) = layout(&p, PageSize::Stage);
        assert!((w / h - 16.0 / 9.0).abs() < 1e-4);
        let (w, h, ix, iy, iw, ih) = layout(&p, PageSize::A4);
        assert!((w - 841.89).abs() < 0.01 && ix >= 0.0 && iy >= 0.0 && iw <= w && ih <= h);
    }

    #[test]
    fn text_outside_latin_one_gets_its_own_codes_and_is_declared_for_copying() {
        let text: String = (0x4e00..0x4e00 + 110).filter_map(char::from_u32).collect();
        let pdf = build(&[page("One", &text)], &Options { page_numbers: true, ..Default::default() }).unwrap();
        let s = String::from_utf8_lossy(&pdf);
        assert_eq!(s.matches("/ToUnicode").count(), 2);
        for ch in text.chars() {
            assert!(s.contains(&format!("<{:04X}>", ch as u32)));
        }
        assert!(s.contains("ET\nQ\nBT\n/F1"), "restore visible text before the page number");
        let mut c = Codes::default();
        let sum = c.encode('∑').unwrap();
        assert_ne!(c.encode('α'), Some(sum));
        assert_eq!(c.encode('∑'), Some(sum));
        assert_eq!(c.encode('\n'), Some(b' '));
    }

    #[test]
    fn a_page_of_greek_and_arrows_builds_a_valid_pdf() {
        let p = page("Gradient ∇f → α", "∇f → α ∑ “quoted” – dash");
        let bytes = build(&[p], &Options::default()).unwrap();
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("ToUnicode") && s.contains("03B1"));
        if let Some(dir) = std::env::var_os("LYTHOS_PDF_DUMP") {
            std::fs::write(std::path::Path::new(&dir).join("greek.pdf"), &bytes).unwrap();
        }
    }
}
