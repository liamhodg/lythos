//! File > Import: an existing slide deck becomes a new deck, built by the agent. Lythos draws each
//! page of the PDF as a picture, opens a new deck and gives the agent both with a fixed request.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use serde_json::{Value, json};

use crate::app::LythosApp;
use crate::chat::Attachment;
use crate::toast::Toast;

const PROMPT: &str = include_str!("import_prompt.md");

/// Asked when the agent first says it has finished, so that no picture is left behind unnoticed.
const AUDIT: &str = "Before you finish, check the pictures. Open every page picture of the source with view_image, those you have not opened and the first and last pages above all. List every picture on every page: photographs and portraits, logos, QR codes, screenshots, figures, plots and diagrams. For each, look at your slide and confirm it is there, or that an animation shows everything it showed. Put any that is missing on its slide now with add_picture and a box, then check the slide. Finish with that list, saying for each picture \"kept\" or what animation replaces it.";

/// A deck whose pages are being drawn.
pub(crate) struct Importing {
    name: String,
    source: PathBuf,
    workspace: tempfile::TempDir,
    /// What `file.new` is given.
    template: Value,
    rx: Receiver<Result<Vec<PathBuf>, String>>,
}

impl LythosApp {
    /// File > Import, once a template is chosen: choose a PDF of a slide deck.
    pub fn import_with_picker(&mut self, template: Value) {
        if let Some(path) = self.services.pick_import.as_mut().and_then(|pick| pick()) {
            self.import_deck(&path, template);
        }
    }

    /// Start importing `path`; `import_pump` carries on when its pages are drawn.
    pub fn import_deck(&mut self, path: &Path, template: Value) {
        let name = path.file_name().map_or_else(|| "deck.pdf".to_owned(), |n| n.to_string_lossy().into_owned());
        let extension = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
        let needs = format!("Importing needs {}. {}", self.chat.agent.name(), self.chat.agent.install());
        let refusal = if extension == "pptx" || extension == "ppt" {
            Some("Export it as a PDF from PowerPoint or Keynote, then import the PDF.")
        } else if extension != "pdf" {
            Some("Only a PDF of a slide deck can be imported.")
        } else if self.importing.is_some() || self.chat.running {
            Some("Wait for the reply to finish, then import.")
        } else if self.edits_locked() {
            Some("Leave the slide show before importing.")
        } else if self.chat.agent.find().is_none() {
            Some(needs.as_str())
        } else {
            None
        };
        let Some(render) = self.services.render_pdf else { return };
        if let Some(why) = refusal {
            self.toast = Some(Toast::error(why));
            return;
        }
        let workspace = match crate::chat::private_workspace() {
            Ok(dir) => dir,
            Err(e) => {
                self.toast = Some(Toast::error(format!("Could not prepare the import: {e}")));
                return;
            }
        };
        let dir = workspace.path().join("import");
        let source = dir.join("source.pdf");
        if let Err(e) = std::fs::create_dir_all(&dir).and_then(|()| std::fs::copy(path, &source)) {
            self.toast = Some(Toast::error(format!("Could not read {name}: {e}")));
            return;
        }
        let (tx, rx) = channel();
        let pdf = source.clone();
        std::thread::spawn(move || {
            let _ = tx.send(render(&pdf, &dir.join("pages")));
        });
        self.toast = Some(Toast::info(format!("Reading {name}…")));
        self.ui.backstage = false;
        self.importing = Some(Importing { name, source, workspace, template, rx });
    }

    /// When the pages are drawn: a new deck, and the agent asked to fill it.
    pub(crate) fn import_pump(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.importing else { return };
        let outcome = match job.rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
                return;
            }
            Err(TryRecvError::Disconnected) => Err("The pages could not be drawn.".to_owned()),
        };
        let Some(job) = self.importing.take() else { return };
        let pages = match outcome {
            Ok(p) => p,
            Err(why) => {
                self.toast = Some(Toast::error(why));
                return;
            }
        };
        if self.run("file.new", json!({ "template": job.template })).is_none() {
            return;
        }
        let Some(uid) = self.session.active().map(|d| d.uid) else { return };
        self.chat.reset_for(uid);
        let text = request(&job.name, &job.source, &pages);
        self.chat.workspace = Some(job.workspace);
        self.chat.shared.extend(pages);
        self.chat.audit = Some(AUDIT.to_owned());
        let attached = [Attachment { name: job.name.clone(), path: job.source }];
        self.ui.chat_open = true;
        self.chat_start(&text, &attached, Some(&format!("Import {}", job.name)));
    }
}

/// The fixed request, with this deck's particulars.
fn request(name: &str, source: &Path, pages: &[PathBuf]) -> String {
    let folder = pages.first().and_then(|p| p.parent()).unwrap_or(source);
    let last = pages.last().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    PROMPT
        .replace("{PAGE_COUNT}", &pages.len().to_string())
        .replace("{SOURCE}", &source.display().to_string())
        .replace("{PAGES}", &folder.display().to_string())
        .replace("{LAST}", &last)
        // Last, so that braces in a file's name are left as they are.
        .replace("{FILE_NAME}", name)
}

/// The part `[x0, y0, x1, y1]` of a PNG, and a short tag saying where it was.
pub(crate) fn crop(bytes: &[u8], area: &Value) -> Result<(Vec<u8>, String), String> {
    let n: Vec<f64> = area.as_array().map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
    let [x0, y0, x1, y1] = n[..] else { return Err("`box` is [x0, y0, x1, y1] in pixels.".into()) };
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|_| "Only a PNG can be cut with `box`.".to_owned())?;
    let (iw, ih) = (reader.info().width, reader.info().height);
    if u64::from(iw) * u64::from(ih) > 40_000_000 {
        return Err("That picture is too large to cut.".into());
    }
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).map_err(|e| e.to_string())?;
    let clamp = |v: f64, max: u32| v.round().clamp(0.0, f64::from(max)) as u32;
    let (x0, y0, x1, y1) = (clamp(x0, iw), clamp(y0, ih), clamp(x1, iw), clamp(y1, ih));
    if x1 < x0 + 8 || y1 < y0 + 8 {
        return Err(format!("That box holds nothing: the picture is {iw} × {ih} pixels."));
    }
    let step = info.color_type.samples();
    let row = iw as usize * step;
    let mut part = Vec::with_capacity((x1 - x0) as usize * (y1 - y0) as usize * step);
    for y in y0..y1 {
        let at = y as usize * row;
        part.extend_from_slice(&pixels[at + x0 as usize * step..at + x1 as usize * step]);
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, x1 - x0, y1 - y0);
    encoder.set_color(info.color_type);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.write_header().and_then(|mut w| w.write_image_data(&part)).map_err(|e| e.to_string())?;
    Ok((out, format!("{x0}-{y0}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_cuts_that_part_of_a_picture() {
        let mut png_bytes = Vec::new();
        let mut pixels = vec![255u8; 20 * 10 * 3];
        pixels[(2 * 20 + 3) * 3..][..3].copy_from_slice(&[1, 2, 3]);
        let mut e = png::Encoder::new(&mut png_bytes, 20, 10);
        e.set_color(png::ColorType::Rgb);
        e.set_depth(png::BitDepth::Eight);
        e.write_header().and_then(|mut w| w.write_image_data(&pixels)).unwrap();
        let (cut, at) = crop(&png_bytes, &json!([3, 2, 15, 10])).unwrap();
        let mut r = png::Decoder::new(std::io::Cursor::new(&cut[..])).read_info().unwrap();
        assert_eq!((r.info().width, r.info().height, at.as_str()), (12, 8, "3-2"));
        let mut got = vec![0; r.output_buffer_size()];
        r.next_frame(&mut got).unwrap();
        assert_eq!(&got[..3], &[1, 2, 3]);
        assert!(crop(&png_bytes, &json!([50, 0, 60, 9])).is_err(), "outside the picture");
        assert!(crop(&png_bytes, &json!([1, 2])).is_err());
    }

    #[test]
    fn the_request_names_the_file_and_its_pages_and_leaves_no_blanks() {
        let pages = vec![PathBuf::from("/t/pages/page-001.png"), PathBuf::from("/t/pages/page-002.png")];
        let text = request("My {LAST} talk.pdf", Path::new("/t/source.pdf"), &pages);
        assert!(text.contains("view_image") && text.contains("/t/source.pdf"));
        assert!(text.contains("\"My {LAST} talk.pdf\" (2 pages)"));
        assert!(text.contains("/t/pages") && text.contains("page-002.png"));
        assert!(!text.replace("My {LAST} talk.pdf", "").contains('{'), "every blank is filled");
    }
}
