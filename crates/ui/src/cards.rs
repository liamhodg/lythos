//! The card list the thumbnail panel shows: one row per card, grouped into sections derived from
//! the cards' tags.

use lythos_model::{DeckText, Kind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// 0-based card index.
    pub index: usize,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Section {
    pub name: String,
    pub rows: Vec<Row>,
}

/// Visible text of inline HTML: tags dropped, the common entities decoded, spaces collapsed.
pub fn plain_text(html: &str) -> String {
    let mut out = String::with_capacity(html.len());
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if in_tag => {}
            _ => out.push(c),
        }
    }
    let out = out.replace("&nbsp;", " ").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn first_text(b: &lythos_model::Block) -> Option<&str> {
    match b.kind() {
        Kind::Title => b.title.as_deref(),
        Kind::Text => b.text.as_deref(),
        Kind::Html | Kind::Tex => b.html.as_deref().or(b.tex.as_deref()),
        _ => None,
    }
}

fn title_of(s: &lythos_model::Slide) -> String {
    let pick = s
        .blocks
        .iter()
        .find(|b| b.kind() == Kind::Title)
        .or_else(|| s.blocks.iter().find(|b| first_text(b).is_some_and(|t| !plain_text(t).is_empty())));
    let t = pick.and_then(first_text).map(plain_text).unwrap_or_default();
    if t.is_empty() {
        return "(empty card)".into();
    }
    if t.chars().count() > 80 { format!("{}…", t.chars().take(79).collect::<String>()) } else { t }
}

/// The tag that names a card: its first one with any text, as `(block, text)`. A blank tag
/// draws nothing on the slide, so it must not hide the one below it.
pub fn naming_tag(s: &lythos_model::Slide) -> Option<(usize, String)> {
    s.blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind() == Kind::Tag)
        .find_map(|(i, b)| b.tag.as_deref().map(plain_text).filter(|t| !t.is_empty()).map(|t| (i, t)))
}

/// Consecutive cards whose first tag has the same text form one section named after it; cards
/// with no tag form a section named "Untitled".
pub fn sections(text: &DeckText) -> Vec<Section> {
    let mut out: Vec<Section> = Vec::new();
    for (index, s) in text.slides.iter().enumerate() {
        let name = naming_tag(s).map_or_else(|| "Untitled".to_owned(), |(_, name)| name);
        let row = Row { index, title: title_of(s) };
        match out.last_mut() {
            Some(last) if last.name == name => last.rows.push(row),
            _ => out.push(Section { name, rows: vec![row] }),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_text_drops_tags_and_decodes_entities() {
        assert_eq!(plain_text("A<sup>1,2</sup> &amp; <i>b</i>"), "A 1,2 & b");
        assert_eq!(plain_text("<div class=\"x\">one</div><div>two</div>"), "one two");
    }

    #[test]
    fn sections_group_consecutive_cards_by_first_tag() {
        let t = DeckText::parse(
            r#"{"slides":[
              {"blocks":[{"html":"<p>Intro</p>"}]},
              {"blocks":[{"tag":"Method"},{"title":"One"}]},
              {"blocks":[{"tag":"Method"},{"title":"Two"}]},
              {"blocks":[{"tag":"Results"},{"title":"Three"}]},
              {"blocks":[{"tag":"Method"},{"title":"Four"}]}
            ]}"#,
        )
        .unwrap();
        let s = sections(&t);
        let names: Vec<_> = s.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Untitled", "Method", "Results", "Method"]);
        assert_eq!(s[1].rows.iter().map(|r| r.index).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(s[0].rows[0].title, "Intro");
        assert_eq!(s[3].rows[0].title, "Four");
    }

    #[test]
    fn long_and_empty_titles_are_handled() {
        let t = DeckText::parse(&format!(r#"{{"slides":[{{"blocks":[{{"title":"{}"}}]}},{{"blocks":[]}}]}}"#, "x".repeat(200))).unwrap();
        let s = sections(&t);
        assert_eq!(s[0].rows[0].title.chars().count(), 80);
        assert_eq!(s[0].rows[1].title, "(empty card)");
    }

    #[test]
    fn a_blank_tag_does_not_hide_the_one_below_it() {
        let t = DeckText::parse(r#"{"slides":[{"blocks":[{"tag":" "},{"tag":"Method"},{"title":"One"}]}]}"#).expect("parse");
        assert_eq!(sections(&t)[0].name, "Method");
        assert_eq!(naming_tag(&t.slides[0]).map(|n| n.0), Some(1));
    }
}
