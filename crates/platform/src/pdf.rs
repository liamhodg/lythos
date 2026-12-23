//! A PDF's pages as PNG pictures, for File > Import. macOS draws them itself; elsewhere
//! `pdftoppm` (poppler) does.

use std::path::{Path, PathBuf};

/// The longer side of a page's picture, in pixels.
const LONG_EDGE: f64 = 1600.0;
/// A longer document is refused: each page is a slide for the agent to build.
const MAX_PAGES: usize = 150;

fn too_long(n: usize) -> String {
    format!("This PDF has {n} pages; the most that can be imported is {MAX_PAGES}.")
}

/// Write `page-001.png`, `page-002.png`… into `dir`, which is made if need be.
#[cfg(target_os = "macos")]
pub fn render_pages(pdf: &Path, dir: &Path) -> Result<Vec<PathBuf>, String> {
    use objc2_core_foundation::CFURL;
    use objc2_core_graphics::CGPDFDocument;

    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let document = CFURL::from_file_path(pdf).and_then(|u| CGPDFDocument::with_url(Some(&u))).ok_or("This file cannot be read as a PDF.")?;
    if !CGPDFDocument::is_unlocked(Some(&document)) {
        return Err("This PDF is password protected.".into());
    }
    let count = CGPDFDocument::number_of_pages(Some(&document));
    if count == 0 {
        return Err("This PDF has no pages.".into());
    }
    if count > MAX_PAGES {
        return Err(too_long(count));
    }
    (1..=count)
        .map(|n| {
            let page = CGPDFDocument::page(Some(&document), n).ok_or_else(|| format!("Page {n} cannot be read."))?;
            let (w, h, pixels) = draw(&page).ok_or_else(|| format!("Page {n} cannot be drawn."))?;
            let path = dir.join(format!("page-{n:03}.png"));
            let file = std::fs::File::create(&path).map_err(|e| e.to_string())?;
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.write_header().and_then(|mut wr| wr.write_image_data(&pixels)).map_err(|e| e.to_string())?;
            Ok(path)
        })
        .collect()
}

/// One page on white, as RGBA.
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
fn draw(page: &objc2_core_graphics::CGPDFPage) -> Option<(u32, u32, Vec<u8>)> {
    use objc2_core_foundation::{CGPoint, CGRect, CGSize};
    use objc2_core_graphics::{CGBitmapContextCreate, CGColorSpace, CGContext, CGImageAlphaInfo, CGPDFBox, CGPDFPage};

    let crop = CGPDFPage::box_rect(Some(page), CGPDFBox::CropBox);
    let turned = CGPDFPage::rotation_angle(Some(page)).rem_euclid(180) == 90;
    let (pw, ph) = if turned { (crop.size.height, crop.size.width) } else { (crop.size.width, crop.size.height) };
    if !(pw > 0.0 && ph > 0.0) {
        return None;
    }
    let scale = LONG_EDGE / pw.max(ph);
    let (w, h) = (((pw * scale).round() as usize).max(1), ((ph * scale).round() as usize).max(1));
    let mut pixels = vec![255u8; w * h * 4];
    let space = CGColorSpace::new_device_rgb()?;
    // SAFETY: `pixels` holds `h` rows of `w * 4` bytes, as described, and outlives the context,
    // which is dropped before the buffer is read.
    let context = unsafe { CGBitmapContextCreate(pixels.as_mut_ptr().cast(), w, h, 8, w * 4, Some(&space), CGImageAlphaInfo::PremultipliedLast.0) }?;
    CGContext::scale_ctm(Some(&context), scale, scale);
    let target = CGRect::new(CGPoint::new(0.0, 0.0), CGSize::new(pw, ph));
    CGContext::concat_ctm(Some(&context), CGPDFPage::drawing_transform(Some(page), CGPDFBox::CropBox, target, 0, true));
    CGContext::draw_pdf_page(Some(&context), Some(page));
    drop(context);
    Some((u32::try_from(w).ok()?, u32::try_from(h).ok()?, pixels))
}

#[cfg(not(target_os = "macos"))]
pub fn render_pages(pdf: &Path, dir: &Path) -> Result<Vec<PathBuf>, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let done = std::process::Command::new("pdftoppm")
        .args(["-png", "-scale-to", &(LONG_EDGE as u32).to_string(), "-l", &(MAX_PAGES + 1).to_string()])
        .arg(pdf)
        .arg(dir.join("page"))
        .status()
        .map_err(|_| "Importing a PDF needs pdftoppm (the poppler-utils package).".to_owned())?;
    if !done.success() {
        return Err("This file cannot be read as a PDF.".into());
    }
    let mut pages: Vec<PathBuf> = std::fs::read_dir(dir).map_err(|e| e.to_string())?.flatten().map(|e| e.path()).collect();
    // `pdftoppm` pads numbers to the width of the last one; give them the names macOS uses.
    pages.sort_by_key(|p| (p.as_os_str().len(), p.clone()));
    if pages.is_empty() {
        return Err("This PDF has no pages.".into());
    }
    if pages.len() > MAX_PAGES {
        return Err(too_long(pages.len()));
    }
    pages
        .into_iter()
        .enumerate()
        .map(|(i, from)| {
            let to = dir.join(format!("page-{:03}.png", i + 1));
            std::fs::rename(&from, &to).map_err(|e| e.to_string())?;
            Ok(to)
        })
        .collect()
}
