//! The looks a new deck can start from. They share one page and one set of files; each swaps the
//! colours and typefaces written into them and adds its own rules. Colours stay written out, so the
//! runtime's palette can find them.

/// One look on offer under File > New.
pub struct Theme {
    /// The `template` of `file.new`.
    pub id: &'static str,
    pub name: &'static str,
    /// Page, heading colour and accent, for the picture of it in the New page.
    pub colours: [u32; 3],
    /// `--bg --ink --soft --dim --red --red2 --teal --gold`.
    palette: [u32; 8],
    /// Card panels and soft shadows, as `r,g,b`.
    panel: &'static str,
    shade: &'static str,
    /// The small tag above a heading, and the text on it.
    chip: &'static str,
    chip_ink: &'static str,
    /// The text face, and the sheets it needs besides the maths faces.
    body: &'static str,
    fonts: &'static str,
    rules: &'static str,
    /// The 3D studio: background and floor.
    studio: [u32; 2],
}

const SCHOLA: &str = "Schola,'Century Schoolbook','TeX Gyre Schola',Georgia,serif";

pub const THEMES: [Theme; 5] = [
    Theme {
        id: "parchment",
        name: "Parchment",
        colours: [0xF1EADB, 0x1D1A17, 0xB3301A],
        palette: [0xF1EADB, 0x1D1A17, 0x4D4740, 0x7A7166, 0xB3301A, 0x8E1F0E, 0x0F7F9C, 0x9C6B07],
        panel: "255,250,238",
        shade: "60,40,20",
        chip: "linear-gradient(90deg,#8E1F0E 0%,#4a0f06 70%,#1d0703 100%)",
        chip_ink: "#FBF3E2",
        body: SCHOLA,
        fonts: include_str!("../template/fonts/schola.css"),
        rules: "",
        studio: [0xF1EADB, 0xEBE1CD],
    },
    Theme {
        id: "harbour",
        name: "Harbour",
        colours: [0xFFFFFF, 0x094183, 0x3A86BD],
        palette: [0xFFFFFF, 0x14161A, 0x33373F, 0x6B7280, 0x094183, 0x094183, 0x3A86BD, 0x5F7FA6],
        panel: "255,255,255",
        shade: "9,40,90",
        chip: "#094183",
        chip_ink: "#FFFFFF",
        body: "Carlito,Calibri,'Segoe UI',Arial,sans-serif",
        fonts: include_str!("../template/fonts/carlito.css"),
        rules: include_str!("../template/themes/harbour.css"),
        studio: [0xFFFFFF, 0xEEF2F7],
    },
    Theme {
        id: "pinboard",
        name: "Pinboard",
        colours: [0xFFFFFF, 0x3333B3, 0xD1D1F0],
        palette: [0xFFFFFF, 0x111111, 0x222228, 0x66667A, 0x3333B3, 0x26268C, 0x336655, 0xC76400],
        panel: "255,255,255",
        shade: "40,40,110",
        chip: "#3333B3",
        chip_ink: "#FFFFFF",
        body: "LMSans,'Latin Modern Sans','CMU Sans Serif',Helvetica,sans-serif",
        fonts: include_str!("../template/fonts/lmsans.css"),
        rules: include_str!("../template/themes/pinboard.css"),
        studio: [0xFFFFFF, 0xF0F0F9],
    },
    Theme {
        id: "marigold",
        name: "Marigold",
        colours: [0xFFFFFF, 0x05053A, 0xFCBD0A],
        palette: [0xFFFFFF, 0x05053A, 0x24244A, 0x6A6A80, 0x05053A, 0x05053A, 0x2F6F8F, 0xB98500],
        panel: "255,255,255",
        shade: "20,20,60",
        chip: "#05053A",
        chip_ink: "#FFFFFF",
        body: SCHOLA,
        fonts: include_str!("../template/fonts/schola.css"),
        rules: include_str!("../template/themes/marigold.css"),
        studio: [0xFFFFFF, 0xF3F3F6],
    },
    Theme {
        id: "bookends",
        name: "Bookends",
        colours: [0xFFFFFF, 0x001A4D, 0x004B81],
        palette: [0xFFFFFF, 0x0B0B0F, 0x2A2D36, 0x6B7080, 0x004B81, 0x001A4D, 0x0F7F9C, 0x9C6B07],
        panel: "255,255,255",
        shade: "0,26,77",
        chip: "#004B81",
        chip_ink: "#FFFFFF",
        body: "Montserrat,'Avenir Next','Segoe UI',Arial,sans-serif",
        fonts: include_str!("../template/fonts/montserrat.css"),
        rules: include_str!("../template/themes/bookends.css"),
        studio: [0xFFFFFF, 0xEEF1F5],
    },
];

pub fn theme(id: &str) -> Option<&'static Theme> {
    THEMES.iter().find(|t| t.id == id)
}

fn rgb(c: u32) -> String {
    format!("{},{},{}", c >> 16, (c >> 8) & 255, c & 255)
}

impl Theme {
    pub(crate) fn page(&self) -> String {
        let [bg, ink, soft, dim, red, red2, teal, gold] = self.palette;
        let root = format!(
            ":root{{--bg:#{bg:06X};--ink:#{ink:06X};--soft:#{soft:06X};--dim:#{dim:06X};--red:#{red:06X};--red2:#{red2:06X};--teal:#{teal:06X};--gold:#{gold:06X};--body:{}}}",
            self.body
        );
        // The shared page is written in Parchment's colours and face.
        let mut page = include_str!("../template/index.html")
            .replace("241,234,219", &rgb(bg))
            .replace("255,250,238", self.panel)
            .replace("251,247,238", self.panel)
            .replace("255,251,242", self.panel)
            .replace("120,95,70", self.shade)
            .replace("60,40,20", self.shade)
            .replace("linear-gradient(90deg,#8E1F0E 0%,#4a0f06 70%,#1d0703 100%)", self.chip)
            .replace("#FBF3E2", self.chip_ink)
            .replace(SCHOLA, self.body)
            .replace("Schola,serif", self.body);
        page = page.replace("/*theme:root*/", &root).replace("/*theme:rules*/", self.rules.trim_end());
        page
    }

    pub(crate) fn fonts(&self) -> String {
        format!("{}{}", self.fonts, include_str!("../template/fonts/maths.css"))
    }

    pub(crate) fn studio(&self) -> String {
        let [background, floor] = self.studio;
        include_str!("../template/studio.js").replace("background: 0xf1eadb,", &format!("background: 0x{background:06x},\n  floor: 0x{floor:06x},"))
    }
}
