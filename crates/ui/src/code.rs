use crate::app::LythosApp;
use crate::theme::{self, Tokens};
use egui::{
    Color32, FontId, RichText,
    text::{CCursor, CCursorRange, LayoutJob, TextFormat},
};
use lythos_engine::cmd::file::ArchiveOperation;
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Plain,
    Comment,
    Str,
    Number,
    Keyword,
    Tag,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    Js,
    Css,
    Html,
}

pub fn lang_of(member: &str) -> Lang {
    if member.ends_with(".css") {
        Lang::Css
    } else if member.ends_with(".html") {
        Lang::Html
    } else {
        Lang::Js
    }
}

#[rustfmt::skip]
const KEYWORDS: &[&str] = &[
    "const", "let", "var", "function", "return", "if", "else", "for", "while", "do",
    "break", "continue", "new", "class", "extends", "import", "export", "from", "default", "async",
    "await", "of", "in", "typeof", "instanceof", "this", "null", "undefined", "true", "false",
    "switch", "case", "try", "catch", "finally", "throw", "static", "get", "set", "yield",
    "void",
];

#[derive(Default)]
pub struct CodeDraft {
    pub member: String,
    pub loaded: String,
    pub buf: String,
    /// Byte offset where the next search starts.
    pos: usize,
}

impl CodeDraft {
    fn is_dirty(&self) -> bool {
        self.buf != self.loaded
    }
}

#[derive(Default)]
pub(crate) struct CodeEditor {
    drafts: std::collections::HashMap<u64, CodeDraft>,
    find: String,
    replacement: String,
    match_case: bool,
}

impl CodeEditor {
    pub(crate) fn retain_open(&mut self, session: &lythos_engine::Session) {
        self.drafts.retain(|&uid, _| session.document(uid).is_some());
    }

    pub(crate) fn dirty(&self, doc: &lythos_engine::DocState) -> bool {
        self.drafts.get(&doc.uid).is_some_and(CodeDraft::is_dirty)
    }
}

impl LythosApp {
    pub fn code_draft(&mut self) -> Option<&mut CodeDraft> {
        Some(self.code.drafts.entry(self.session.active()?.uid).or_default())
    }
}

pub fn tokenize(text: &str, lang: Lang) -> Vec<(Range<usize>, Kind)> {
    let b = text.as_bytes();
    let mut out: Vec<(Range<usize>, Kind)> = Vec::new();
    let push = |r: Range<usize>, k: Kind, out: &mut Vec<(Range<usize>, Kind)>| {
        if r.start < r.end {
            out.push((r, k));
        }
    };
    let mut i = 0;
    let mut plain = 0;
    let find_from = |from: usize, pat: &str| text[from..].find(pat).map_or(text.len(), |p| from + p + pat.len());
    while i < b.len() {
        let c = b[i];
        let start = i;
        let tok: Option<(usize, Kind)> = if lang == Lang::Html {
            if text[i..].starts_with("<!--") {
                Some((find_from(i, "-->"), Kind::Comment))
            } else if c == b'<'
                && b.get(i + 1).is_some_and(|n| n.is_ascii_alphabetic() || *n == b'/' || *n == b'!')
            {
                Some((find_from(i, ">"), Kind::Tag))
            } else {
                None
            }
        } else if text[i..].starts_with("/*") {
            Some((find_from(i, "*/"), Kind::Comment))
        } else if lang == Lang::Js && text[i..].starts_with("//") {
            Some((text[i..].find('\n').map_or(text.len(), |p| i + p), Kind::Comment))
        } else if c == b'"' || c == b'\'' || (c == b'`' && lang == Lang::Js) {
            let mut j = i + 1;
            while j < b.len() && b[j] != c && !(b[j] == b'\n' && c != b'`') {
                j += if b[j] == b'\\' { 2 } else { 1 };
            }
            Some(((j + 1).min(text.len()), Kind::Str))
        } else if c.is_ascii_digit() && !(i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_')) {
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'.') {
                j += 1;
            }
            Some((j, Kind::Number))
        } else if lang == Lang::Js && (c.is_ascii_alphabetic() || c == b'_' || c == b'$') {
            let mut j = i + 1;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'_' || b[j] == b'$') {
                j += 1;
            }
            Some((j, if KEYWORDS.contains(&&text[i..j]) { Kind::Keyword } else { Kind::Plain }))
        } else if lang == Lang::Css && c == b'#' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_ascii_hexdigit() {
                j += 1;
            }
            (j > i + 1).then_some((j, Kind::Number))
        } else {
            None
        };
        match tok {
            Some((end, k)) => {
                let end = end.max(i + 1);
                let end = (end..=text.len()).find(|e| text.is_char_boundary(*e)).unwrap_or(text.len());
                if k == Kind::Plain {
                    i = end;
                    continue;
                }
                push(plain..start, Kind::Plain, &mut out);
                push(start..end, k, &mut out);
                i = end;
                plain = end;
            }
            None => {
                i += 1;
                while i < b.len() && !text.is_char_boundary(i) {
                    i += 1;
                }
            }
        }
    }
    push(plain..text.len(), Kind::Plain, &mut out);
    out
}

/// Byte ranges of every match.
pub fn find_all(text: &str, needle: &str, case: bool) -> Vec<Range<usize>> {
    if needle.is_empty() {
        return Vec::new();
    }
    if !case {
        return find_all(&text.to_ascii_lowercase(), &needle.to_ascii_lowercase(), true);
    }
    text.match_indices(needle).map(|(start, m)| start..start + m.len()).collect()
}

pub fn next_match(ms: &[Range<usize>], pos: usize) -> Option<Range<usize>> {
    ms.iter().find(|m| m.start >= pos).or_else(|| ms.first()).cloned()
}

fn replace_all(text: &str, ms: &[Range<usize>], with: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for m in ms {
        out.push_str(&text[at..m.start]);
        out.push_str(with);
        at = m.end;
    }
    out.push_str(&text[at..]);
    out
}

fn colour(k: Kind, dark: bool, plain: Color32) -> Color32 {
    let (l, d) = match k {
        Kind::Plain => return plain,
        Kind::Comment => (Color32::from_rgb(0x6A, 0x8A, 0x5E), Color32::from_rgb(0x7C, 0xA6, 0x68)),
        Kind::Str => (Color32::from_rgb(0xA3, 0x4A, 0x1C), Color32::from_rgb(0xE0, 0x9A, 0x6B)),
        Kind::Number => (Color32::from_rgb(0x1C, 0x6E, 0x8C), Color32::from_rgb(0x7F, 0xC8, 0xE6)),
        Kind::Keyword => (Color32::from_rgb(0x9C, 0x2B, 0x7A), Color32::from_rgb(0xD8, 0x8B, 0xC9)),
        Kind::Tag => (Color32::from_rgb(0x2B, 0x5C, 0xA8), Color32::from_rgb(0x82, 0xAA, 0xE8)),
    };
    if dark { d } else { l }
}

const LARGE_SCRIPT: usize = 250_000;

fn job(text: &str, lang: Lang, matches: &[Range<usize>], tk: &Tokens) -> LayoutJob {
    let font = FontId::monospace(12.5);
    let mut job = LayoutJob::default();
    job.wrap.max_width = f32::INFINITY;
    let hl = if tk.dark {
        Color32::from_rgba_unmultiplied(0xE0, 0xB0, 0x30, 120)
    } else {
        Color32::from_rgba_unmultiplied(0xFF, 0xD2, 0x4A, 170)
    };
    let mut mi = 0;
    // Colouring a very large file would be felt on every keystroke, so it is left plain.
    let toks = if text.len() > LARGE_SCRIPT { vec![(0..text.len(), Kind::Plain)] } else { tokenize(text, lang) };
    for (r, k) in toks {
        let mut at = r.start;
        while at < r.end {
            while mi < matches.len() && matches[mi].end <= at {
                mi += 1;
            }
            let (end, bg) = match matches.get(mi) {
                Some(m) if m.start <= at => (m.end.min(r.end), hl),
                Some(m) if m.start < r.end => (m.start, Color32::TRANSPARENT),
                _ => (r.end, Color32::TRANSPARENT),
            };
            job.append(
                &text[at..end],
                0.0,
                TextFormat {
                    font_id: font.clone(),
                    color: colour(k, tk.dark, tk.text),
                    background: bg,
                    ..Default::default()
                },
            );
            at = end;
        }
    }
    job
}

fn char_index(text: &str, byte: usize) -> usize {
    text[..byte].chars().count()
}

struct Drawn {
    key: u64,
    job: LayoutJob,
    matches: Vec<Range<usize>>,
}

fn drawn(ui: &egui::Ui, text: &str, find: &str, case: bool, lang: Lang, tk: &Tokens) -> std::sync::Arc<Drawn> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (text, find, case, lang as u8, tk.dark).hash(&mut h);
    let key = h.finish();
    let id = egui::Id::unique("lythos-code-drawn");
    if let Some(d) = ui.data(|d| d.get_temp::<std::sync::Arc<Drawn>>(id)).filter(|d| d.key == key) {
        return d;
    }
    let matches = find_all(text, find, case);
    let job = job(text, lang, &matches, tk);
    let d = std::sync::Arc::new(Drawn { key, job, matches });
    ui.data_mut(|m| m.insert_temp(id, d.clone()));
    d
}

pub fn panel(app: &mut LythosApp, ui: &mut egui::Ui, tk: &Tokens) {
    use lythos_chrome::{icons::Icon, widgets::small_button};
    let can_apply = !app.edits_locked();
    let Some(doc) = app.session.active() else { return };
    let uid = doc.uid;
    let draft = app.code.drafts.entry(uid).or_default();
    ui.set_max_width(ui.available_width());
    ui.horizontal(|ui| {
        ui.label(RichText::new("Code").font(theme::bold(14.0)).color(tk.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if small_button(ui, Icon::Close, "Close", true, false).clicked() {
                app.ui.code_open = false;
            }
        });
    });
    ui.add_space(6.0);
    let mut pick: Option<String> = None;
    let shown = if draft.member.is_empty() { "Choose a file".to_owned() } else { draft.member.clone() };
    let combo = egui::ComboBox::from_id_salt("code-member")
        .width(ui.available_width())
        .selected_text(shown)
        .show_ui(ui, |ui| {
            for (name, entry) in doc.archive().iter() {
                if (name.ends_with(".js") || name.ends_with(".css") || name == "index.html")
                    && !name.contains("lib/three")
                    && entry.bytes.len() < 400_000
                    && ui.selectable_label(name == draft.member, name).clicked()
                {
                    pick = Some(name.to_owned());
                }
            }
        });
    combo.response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, "File"));
    if pick.is_some() && draft.is_dirty() {
        app.toast = Some(crate::toast::Toast::info("Apply or revert the current file before switching files."));
    } else if let Some(m) = pick {
        let text =
            doc.archive().get(&m).map(|e| String::from_utf8_lossy(&e.bytes).into_owned()).unwrap_or_default();
        *draft = CodeDraft { member: m, loaded: text.clone(), buf: text, pos: 0 };
    }
    if draft.member.is_empty() {
        return;
    }
    let dirty = draft.is_dirty();
    let apply = ui
        .horizontal(|ui| {
            let apply = ui.add_enabled(dirty && can_apply, egui::Button::new("Apply")).clicked();
            if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                draft.buf.clone_from(&draft.loaded);
            }
            apply
        })
        .inner;
    if apply
        && app.commit_drafts()
        && let Some(doc) = app.session.active()
    {
        let draft = app.code.drafts.entry(uid).or_default();
        if doc.archive().get(&draft.member).is_none_or(|e| e.bytes.as_ref() != draft.loaded.as_bytes()) {
            app.toast = Some(crate::toast::Toast::error(
                "This file has changed since you opened it. Copy your edits before reloading it.",
            ));
        } else {
            let op =
                ArchiveOperation::Replace { member: draft.member.clone(), bytes: draft.buf.as_bytes().to_vec() };
            match app.session.execute_archive(doc.context(), op) {
                Ok(_) => draft.loaded.clone_from(&draft.buf),
                Err(e) => app.toast = Some(crate::toast::Toast::error(e.to_string())),
            }
        }
    }
    ui.add_space(4.0);
    app.code.editor(uid, ui, tk);
}

impl CodeEditor {
    fn editor(&mut self, uid: u64, ui: &mut egui::Ui, tk: &Tokens) {
        let draft = self.drafts.entry(uid).or_default();
        let editor_id = egui::Id::unique("lythos-code-editor").with((uid, &draft.member));
        let lang = lang_of(&draft.member);
        let ms = &drawn(ui, &draft.buf, &self.find, self.match_case, lang, tk).matches;
        let dim = tk.text_dim;
        let small = |t: &str| RichText::new(t.to_owned()).font(theme::font(12.0)).color(dim);
        let (enter, next) = egui::Sides::new().show(
            ui,
            |ui| {
                let lid = ui.label(small("Find")).id;
                let r = ui
                    .add(egui::TextEdit::singleline(&mut self.find).desired_width(ui.available_width().max(40.0)))
                    .labelled_by(lid);
                if r.changed() {
                    draft.pos = 0;
                }
                r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
            },
            |ui| {
                let next = ui.add_enabled(!ms.is_empty(), egui::Button::new("Next")).clicked();
                ui.label(small(&format!("{} found", ms.len())));
                next
            },
        );
        let (_, (replace_every, replace_one)) = egui::Sides::new().show(
            ui,
            |ui| {
                let lid = ui.label(small("Replace")).id;
                ui.add(
                    egui::TextEdit::singleline(&mut self.replacement)
                        .desired_width(ui.available_width().max(40.0)),
                )
                .labelled_by(lid);
            },
            |ui| {
                let all = ui.add_enabled(!ms.is_empty(), egui::Button::new("Replace all")).clicked();
                let one = ui.add_enabled(!ms.is_empty(), egui::Button::new("Replace")).clicked();
                (all, one)
            },
        );
        let mut go_next = enter || next;
        ui.checkbox(&mut self.match_case, "Match case");
        ui.add_space(4.0);

        if replace_every {
            draft.buf = replace_all(&draft.buf, ms, &self.replacement);
            draft.pos = 0;
        } else if replace_one && let Some(m) = next_match(ms, draft.pos) {
            draft.buf.replace_range(m.clone(), &self.replacement);
            draft.pos = m.start + self.replacement.len();
            go_next = true;
        }
        if go_next && let Some(m) = next_match(&find_all(&draft.buf, &self.find, self.match_case), draft.pos) {
            let (a, b) = (char_index(&draft.buf, m.start), char_index(&draft.buf, m.end));
            draft.pos = m.end;
            let ctx = ui.ctx().clone();
            let mut st = egui::text_edit::TextEditState::load(&ctx, editor_id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(a), CCursor::new(b))));
            st.store(&ctx, editor_id);
            ui.memory_mut(|m| m.request_focus(editor_id));
        }

        let d = drawn(ui, &draft.buf, &self.find, self.match_case, lang, tk);
        let plain = tk.text;
        let mut layouter = move |ui: &egui::Ui, text: &dyn egui::TextBuffer, _wrap: f32| {
            // While a key is being typed the text is a step ahead of the colouring: draw it plain
            // for that frame rather than colour it by stale ranges.
            let job = if d.job.text == text.as_str() {
                d.job.clone()
            } else {
                let mut j = LayoutJob::default();
                j.wrap.max_width = f32::INFINITY;
                j.append(
                    text.as_str(),
                    0.0,
                    TextFormat { font_id: FontId::monospace(12.5), color: plain, ..Default::default() },
                );
                j
            };
            ui.fonts_mut(|f| f.layout_job(job))
        };
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            let buf = &mut draft.buf;
            let large = buf.len() > LARGE_SCRIPT;
            let editor = |ui: &mut egui::Ui| {
                // TextEdit builds per-character accessibility runs for the entire
                // file. While idle, expose one focusable field and its full value.
                // Use the same widget id and layout for keyboard, pointer and IME.
                let idle = large
                    && !ui.memory(|m| m.has_focus(editor_id))
                    && !ui.rect_contains_pointer(ui.clip_rect())
                    && !ui.input(|i| {
                        i.events.iter().any(|event| {
                            matches!(event, egui::Event::AccessKitActionRequest(_) | egui::Event::Ime(_))
                        })
                    });
                if idle {
                    let galley = layouter(ui, buf, f32::INFINITY);
                    let size = galley.size().max(egui::vec2(
                        ui.available_width(),
                        40. * ui.text_style_height(&egui::TextStyle::Monospace),
                    ));
                    let (_, rect) = ui.allocate_space(size);
                    let r = ui.interact(rect, editor_id, egui::Sense::click_and_drag());
                    ui.painter().galley(rect.min, galley, plain);
                    r.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Code");
                        info.current_text_value = Some(buf.clone());
                        info
                    });
                    return;
                }
                let edit = egui::TextEdit::multiline(buf)
                    .id(editor_id)
                    .code_editor()
                    .layouter(&mut layouter)
                    .desired_width(f32::INFINITY)
                    .desired_rows(40)
                    .lock_focus(true);
                let r = ui.add(if large { edit.frame(egui::Frame::NONE).margin(0) } else { edit });
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::MultilineTextInput, true, "Code"));
            };
            if large {
                egui::Frame::new().fill(tk.card).inner_margin(4).show(ui, editor);
            } else {
                ui.scope(editor);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_cover_the_text_exactly() {
        for (t, l) in [
            ("const a = 'x'; // hi\nlet é = 12;", Lang::Js),
            ("a{color:#fff;/*c*/}", Lang::Css),
            ("<p class=\"a\">héllo</p><!-- c -->", Lang::Html),
        ] {
            let toks = tokenize(t, l);
            let joined: String = toks.iter().map(|(r, _)| &t[r.clone()]).collect();
            assert_eq!(joined, t);
        }
        let toks = tokenize("const a = 1;", Lang::Js);
        assert!(toks.iter().any(|(r, k)| *k == Kind::Keyword && r.len() == 5));
        assert!(toks.iter().any(|(_, k)| *k == Kind::Number));
    }

    #[test]
    fn find_and_replace() {
        let ms = find_all("Aa aA", "aa", false);
        assert_eq!(ms, vec![0..2, 3..5]);
        assert_eq!(find_all("Aa aA", "aa", true), Vec::<Range<usize>>::new());
        assert_eq!(replace_all("Aa aA", &ms, "x"), "x x");
        assert_eq!(next_match(&ms, 1), Some(3..5));
        assert_eq!(next_match(&ms, 4), Some(0..2));
    }
}
