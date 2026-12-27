use std::path::{Path, PathBuf};

pub type PickOpenFn = Box<dyn FnMut() -> Option<PathBuf>>;
pub type PickManyFn = Box<dyn FnMut() -> Vec<PathBuf>>;
pub type PickSaveFn = Box<dyn FnMut(&str) -> Option<PathBuf>>;

pub type PickPictureFn = Box<dyn FnMut() -> Option<PathBuf>>;
/// The picture on the system clipboard, as PNG bytes, if there is one.
pub type ClipboardImageFn = Box<dyn FnMut() -> Option<Vec<u8>>>;

/// Draws each page of a PDF as a picture in a folder. A plain function: it runs on its own thread.
pub type RenderPdfFn = fn(&Path, &Path) -> Result<Vec<PathBuf>, String>;

/// The pointer's place on the screen, in points from the top left.
pub type CursorFn = Box<dyn FnMut() -> Option<(f32, f32)>>;

#[derive(Default)]
pub struct Services {
    pub pick_picture: Option<PickPictureFn>,
    pub clipboard_image: Option<ClipboardImageFn>,
    pub pick_open: Option<PickOpenFn>,
    pub pick_font: Option<PickOpenFn>,
    pub pick_save: Option<PickSaveFn>,
    pub pick_attachments: Option<PickManyFn>,
    pub pick_folder: Option<PickOpenFn>,
    pub pick_import: Option<PickOpenFn>,
    pub render_pdf: Option<RenderPdfFn>,
    /// Asked while files are dragged over the window, when no pointer moves arrive.
    pub cursor: Option<CursorFn>,
}
