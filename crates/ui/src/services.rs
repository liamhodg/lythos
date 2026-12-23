//! What the host application provides: file pickers and the system clipboard. The UI crate
//! draws no native dialogs itself.

use std::path::{Path, PathBuf};

pub type PickOpenFn = Box<dyn FnMut() -> Option<PathBuf>>;
/// Files of any kind, several at once (attachments for chat).
pub type PickManyFn = Box<dyn FnMut() -> Vec<PathBuf>>;
pub type PickSaveFn = Box<dyn FnMut(&str) -> Option<PathBuf>>;

/// A picture file the user chooses.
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
    /// A font file (woff2, woff, ttf, otf) for Design > Add Font.
    pub pick_font: Option<PickOpenFn>,
    pub pick_save: Option<PickSaveFn>,
    /// Files to attach to a message to the agent.
    pub pick_attachments: Option<PickManyFn>,
    /// A folder to write into (Export folder), or to read a deck from.
    pub pick_folder: Option<PickOpenFn>,
    /// A slide deck (PDF or PowerPoint) for File > Import.
    pub pick_import: Option<PickOpenFn>,
    pub render_pdf: Option<RenderPdfFn>,
    /// Asked while files are dragged over the window, when no pointer moves arrive.
    pub cursor: Option<CursorFn>,
}
