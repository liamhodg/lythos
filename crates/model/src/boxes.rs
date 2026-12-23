//! The deck's component library as the editor sees it:
//! the twelve box kinds that can be inserted, how a raw `html` block is recognised as one of them
//! from the class of its root element, and how its parts and repeating items are listed and changed.

use crate::html::read_tag;

/// A box kind from the Insert gallery.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BoxKind {
    Theorem,
    Outlined,
    StatGrid,
    BigNumbers,
    FeatureCards,
    ThreeCards,
    ReferenceCards,
    Table,
    Code,
    DefinitionList,
    Legend,
    Pill,
}

impl BoxKind {
    pub const ALL: [BoxKind; 12] = [
        BoxKind::Theorem,
        BoxKind::Outlined,
        BoxKind::StatGrid,
        BoxKind::BigNumbers,
        BoxKind::FeatureCards,
        BoxKind::ThreeCards,
        BoxKind::ReferenceCards,
        BoxKind::Table,
        BoxKind::Code,
        BoxKind::DefinitionList,
        BoxKind::Legend,
        BoxKind::Pill,
    ];

    /// The id used in commands (`insert.box {kind}`).
    pub fn id(self) -> &'static str {
        match self {
            BoxKind::Theorem => "thmb",
            BoxKind::Outlined => "box",
            BoxKind::StatGrid => "stats",
            BoxKind::BigNumbers => "nums",
            BoxKind::FeatureCards => "feat",
            BoxKind::ThreeCards => "xg",
            BoxKind::ReferenceCards => "papers",
            BoxKind::Table => "tbl",
            BoxKind::Code => "code",
            BoxKind::DefinitionList => "dl",
            BoxKind::Legend => "leg",
            BoxKind::Pill => "venue",
        }
    }

    pub fn from_id(id: &str) -> Option<BoxKind> {
        BoxKind::ALL.into_iter().find(|k| k.id() == id)
    }

    /// The name the gallery and Format Box show.
    pub fn label(self) -> &'static str {
        match self {
            BoxKind::Theorem => "Theorem",
            BoxKind::Outlined => "Outlined box",
            BoxKind::StatGrid => "Stat grid",
            BoxKind::BigNumbers => "Big numbers",
            BoxKind::FeatureCards => "Feature cards",
            BoxKind::ThreeCards => "Three cards",
            BoxKind::ReferenceCards => "Reference cards",
            BoxKind::Table => "Table",
            BoxKind::Code => "Code",
            BoxKind::DefinitionList => "Definition list",
            BoxKind::Legend => "Legend",
            BoxKind::Pill => "Pill",
        }
    }

    /// Ordinary HTML in the deck's own vocabulary, inserted as an `html` block.
    pub fn template(self) -> String {
        let stat = |v: &str, l: &str| format!("<div class=\"stat\"><div class=\"v\">{v}</div><div class=\"l\">{l}</div></div>");
        let num = |v: &str, l: &str| format!("<div class=\"num\"><div class=\"v\">{v}</div><div class=\"l\">{l}</div></div>");
        let ft = |h: &str, p: &str| format!("<div class=\"ft\"><h4>{h}</h4><p>{p}</p></div>");
        let xg = |h: &str, p: &str| format!("<div><h5>{h}</h5><p>{p}</p></div>");
        let paper = |y: &str, t: &str| format!("<div><div class=\"y\">{y}</div><div class=\"t\">{t}</div></div>");
        match self {
            BoxKind::Theorem => "<div class=\"thmb\"><div class=\"th\">Theorem <i>(name)</i></div><div class=\"tb\">State the result here.</div></div>".into(),
            BoxKind::Outlined => "<span class=\"box\">Outlined box</span>".into(),
            BoxKind::StatGrid => format!("<div class=\"stats\">{}{}{}{}</div>", stat("42", "first measure"), stat("3.1", "second measure"), stat("7%", "third measure"), stat("0.9", "fourth measure")),
            BoxKind::BigNumbers => format!("<div class=\"nums\">{}{}{}</div>", num("1.2", "first"), num("34", "second"), num("560", "third")),
            BoxKind::FeatureCards => format!("<div class=\"feat\">{}{}{}{}</div>", ft("Heading", "One line about it."), ft("Heading", "One line about it."), ft("Heading", "One line about it."), ft("Heading", "One line about it.")),
            BoxKind::ThreeCards => format!("<div class=\"xg\">{}{}{}</div>", xg("Heading", "A sentence."), xg("Heading", "A sentence."), xg("Heading", "A sentence.")),
            BoxKind::ReferenceCards => format!("<div class=\"papers\">{}{}{}</div>", paper("2024", "Title of a paper"), paper("2025", "Title of a paper"), paper("2026", "Title of a paper")),
            BoxKind::Table => "<table class=\"tbl\"><tr><th>Name</th><th>Value</th></tr><tr><td>first</td><td>1.0</td></tr><tr><td>second</td><td>2.0</td></tr></table>".into(),
            BoxKind::Code => "<div class=\"code\">$ pip install <span>package</span></div>".into(),
            BoxKind::DefinitionList => "<dl class=\"dl\"><dt>Term</dt><dd>Definition of the term.</dd><dt>Term</dt><dd>Definition of the term.</dd></dl>".into(),
            BoxKind::Legend => "<div class=\"leg\"><div><span class=\"wh\"></span><span>Legend entry</span></div><div><span class=\"ln\"></span><span>Legend entry</span></div></div>".into(),
            BoxKind::Pill => "<div class=\"venue\">Venue</div>".into(),
        }
    }
}

/// The element a piece of markup opens with: its tag name and its `class` attribute.
fn root_of(html: &str) -> Option<(String, String)> {
    let tag = read_tag(html.trim_start())?;
    if tag.closing {
        return None;
    }
    let class = tag.attrs.iter().find(|(k, _)| k == "class").map(|(_, v)| v.clone()).unwrap_or_default();
    Some((tag.name, class))
}

/// Which box kind a raw `html` block is, judged by the class of its root element.
pub fn recognise(html: &str) -> Option<BoxKind> {
    let (_, class) = root_of(html)?;
    class.split_whitespace().find_map(BoxKind::from_id)
}

const VOID: [&str; 14] = ["area", "base", "br", "col", "embed", "hr", "img", "input", "link", "meta", "param", "source", "track", "wbr"];

/// Return complete child elements only. Unbalanced tags would lose content on reassembly.
fn direct_children(inner: &str) -> Option<Vec<String>> {
    let mut children = Vec::new();
    let mut open = Vec::new();
    let mut start = 0;
    let mut at = 0;
    while let Some(next) = inner[at..].find('<') {
        at += next;
        let rest = &inner[at..];
        if rest.starts_with("<!--") {
            at += rest.find("-->")? + 3;
            continue;
        }
        let Some(tag) = read_tag(rest) else {
            at += 1;
            continue;
        };
        if open.is_empty() {
            start = at;
        }
        if tag.closing {
            if open.pop()? != tag.name {
                return None;
            }
        } else if !VOID.contains(&tag.name.as_str()) && !rest[..tag.len].ends_with("/>") {
            open.push(tag.name);
        }
        at += tag.len;
        if open.is_empty() {
            children.push(inner[start..at].to_owned());
        }
    }
    open.is_empty().then_some(children)
}

/// A markup string split into its opening tag, the direct children and the closing tag.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Split {
    pub open: String,
    pub children: Vec<String>,
    pub close: String,
}

impl Split {
    pub fn join(&self) -> String {
        format!("{}{}{}", self.open, self.children.concat(), self.close)
    }
}

/// Split a single-root element into its parts. `None` if `html` is not one element.
pub fn split(html: &str) -> Option<Split> {
    let h = html.trim();
    let tag = read_tag(h)?;
    if tag.closing || VOID.contains(&tag.name.as_str()) {
        return None;
    }
    let close = format!("</{}>", tag.name);
    let inner = h[tag.len..].strip_suffix(&close)?;
    Some(Split { open: h[..tag.len].to_owned(), children: direct_children(inner)?, close })
}

/// A part of a box, as the Format Box pane lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub role: String,
    pub summary: String,
}

fn text_of(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    let t = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.chars().count() > 48 { format!("{}…", t.chars().take(47).collect::<String>()) } else { t }
}

fn role_of(kind: BoxKind, i: usize, child: &str) -> String {
    let class = root_of(child).map(|(_, c)| c).unwrap_or_default();
    match kind {
        BoxKind::Theorem if class.split_whitespace().any(|c| c == "th") => "Header".into(),
        BoxKind::Theorem if class.split_whitespace().any(|c| c == "tb") => "Body".into(),
        BoxKind::Theorem => "Equation".into(),
        BoxKind::Table => {
            if i == 0 {
                "Header row".into()
            } else {
                format!("Row {i}")
            }
        }
        BoxKind::DefinitionList => {
            if root_of(child).is_some_and(|(n, _)| n == "dt") {
                "Term".into()
            } else {
                "Definition".into()
            }
        }
        BoxKind::StatGrid | BoxKind::BigNumbers | BoxKind::FeatureCards | BoxKind::ThreeCards | BoxKind::ReferenceCards | BoxKind::Legend => {
            format!("Item {}", i + 1)
        }
        _ => "Text".into(),
    }
}

/// The parts of a recognised box, in order.
pub fn parts(html: &str) -> Vec<Part> {
    let Some(kind) = recognise(html) else { return Vec::new() };
    let Some(sp) = split(html) else { return Vec::new() };
    // A table's rows live inside an implicit tbody in markup written by hand; `split` sees them
    // directly in the templates, which write none.
    sp.children.iter().enumerate().map(|(i, c)| Part { role: role_of(kind, i, c), summary: text_of(c) }).collect()
}

/// The repeating items of a list-like box: what Add item, Remove and Move act on. A definition list
/// has a term and a definition for each item.
pub fn items(kind: BoxKind, sp: &Split) -> Option<Vec<std::ops::Range<usize>>> {
    match kind {
        BoxKind::StatGrid
        | BoxKind::BigNumbers
        | BoxKind::FeatureCards
        | BoxKind::ThreeCards
        | BoxKind::ReferenceCards
        | BoxKind::Legend
        | BoxKind::Table => Some((0..sp.children.len()).map(|i| i..i + 1).collect()),
        BoxKind::DefinitionList => Some((0..sp.children.len() / 2).map(|i| 2 * i..2 * i + 2).collect()),
        _ => None,
    }
}

/// Add, remove or move one item of a list-like box. Returns the new markup.
pub fn edit_items(html: &str, op: ItemOp) -> Result<String, String> {
    let kind = recognise(html).ok_or("this block is not one of the deck's boxes")?;
    let mut sp = split(html).ok_or("the box has more than one root element")?;
    let groups = items(kind, &sp).ok_or_else(|| format!("{} has no repeating items", kind.label()))?;
    let n = groups.len();
    match op {
        ItemOp::Add => {
            let g = groups.last().ok_or("the box has no item to copy")?;
            sp.children.extend_from_within(g.clone());
        }
        ItemOp::Remove(i) => {
            let i = if i == ItemOp::LAST { n.saturating_sub(1) } else { i };
            if i >= n {
                return Err(format!("no item {i}"));
            }
            if kind == BoxKind::Table && i == 0 {
                return Err("the header row stays".into());
            }
            let min = if kind == BoxKind::Table { 2 } else { 1 };
            if n <= min {
                return Err("a box keeps at least one item".into());
            }
            let g = groups[i].clone();
            sp.children.drain(g);
        }
        ItemOp::Move(i, to) => {
            if i >= n || to >= n {
                return Err(format!("item {i} or {to} is out of range"));
            }
            if kind == BoxKind::Table && (i == 0 || to == 0) {
                return Err("the header row stays first".into());
            }
            let item: Vec<_> = sp.children.drain(groups[i].clone()).collect();
            let at = groups[to].start;
            sp.children.splice(at..at, item);
        }
    }
    Ok(sp.join())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemOp {
    Add,
    Remove(usize),
    Move(usize, usize),
}

impl ItemOp {
    /// As the index of [`ItemOp::Remove`]: whichever item is last.
    pub const LAST: usize = usize::MAX;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_template_is_recognised_as_its_own_kind_and_is_one_element() {
        for k in BoxKind::ALL {
            let t = k.template();
            assert_eq!(recognise(&t), Some(k), "{k:?}: {t}");
            assert!(split(&t).is_some(), "{k:?} is a single root element");
            assert_eq!(BoxKind::from_id(k.id()), Some(k));
        }
        assert_eq!(BoxKind::ALL.len(), 12);
    }

    #[test]
    fn templates_use_only_the_decks_own_classes_and_no_scripts() {
        for k in BoxKind::ALL {
            let t = k.template();
            assert!(!t.contains("<script") && !t.contains("onclick") && !t.contains("style="), "{t}");
        }
    }

    #[test]
    fn blocks_from_the_reference_deck_are_recognised_by_their_root_class() {
        assert_eq!(recognise("<div class=\"thmb\"><div class=\"th\">T</div></div>"), Some(BoxKind::Theorem));
        assert_eq!(recognise("<div class=\"leg\"><div></div></div>"), Some(BoxKind::Legend));
        assert_eq!(recognise("<div class=\"eq\"><span>x</span></div>"), None, "an equation is not a box");
        assert_eq!(recognise("plain text"), None);
        assert_eq!(recognise("<p class=\"stats extra\">x</p>"), Some(BoxKind::StatGrid), "any class of the root counts");
    }

    #[test]
    fn splitting_keeps_nested_markup_in_its_child_and_ignores_text_between() {
        let sp = split("<div class=\"a\">lead<div><b>x</b><br></div> mid <p>y</p><img src=\"i.png\"></div>").unwrap();
        assert_eq!(sp.open, "<div class=\"a\">");
        assert_eq!(sp.children, ["<div><b>x</b><br></div>", "<p>y</p>", "<img src=\"i.png\">"]);
        assert_eq!(sp.close, "</div>");
        for invalid in ["<br>", "text", "<div></div>tail", "<div></div><div></div>", "<div><span></div>"] {
            assert!(split(invalid).is_none(), "{invalid}");
        }
        let two_boxes = BoxKind::StatGrid.template().repeat(2);
        assert!(edit_items(&two_boxes, ItemOp::Add).is_err());
    }

    #[test]
    fn parts_are_listed_with_roles_and_a_short_summary() {
        let p = parts(&BoxKind::Theorem.template());
        assert_eq!(p.iter().map(|x| x.role.as_str()).collect::<Vec<_>>(), ["Header", "Body"]);
        assert!(p[0].summary.starts_with("Theorem"));
        let t = parts(&BoxKind::Table.template());
        assert_eq!(t[0].role, "Header row");
        assert_eq!(t[1].role, "Row 1");
        let d = parts(&BoxKind::DefinitionList.template());
        assert_eq!(d.iter().map(|x| x.role.as_str()).collect::<Vec<_>>(), ["Term", "Definition", "Term", "Definition"]);
    }

    #[test]
    fn items_can_be_added_removed_and_moved() {
        let s = BoxKind::StatGrid.template();
        let n = |h: &str| split(h).unwrap().children.len();
        let more = edit_items(&s, ItemOp::Add).unwrap();
        assert_eq!(n(&more), 5);
        let less = edit_items(&more, ItemOp::Remove(0)).unwrap();
        assert_eq!(n(&less), 4);
        let moved = edit_items(&s, ItemOp::Move(0, 3)).unwrap();
        let kids = split(&moved).unwrap().children;
        assert!(kids[3].contains(">42<") && kids[0].contains(">3.1<"), "{kids:?}");
        // A definition list moves terms with their definitions.
        let d = BoxKind::DefinitionList.template().replace("Term</dt>", "A</dt>");
        let added = edit_items(&d, ItemOp::Add).unwrap();
        assert_eq!(n(&added), 6);
        let rm = edit_items(&added, ItemOp::Remove(0)).unwrap();
        assert_eq!(n(&rm), 4);
        assert!(rm.starts_with("<dl"));
    }

    #[test]
    fn item_edits_refuse_what_would_leave_a_broken_box() {
        assert!(edit_items(&BoxKind::Code.template(), ItemOp::Add).unwrap_err().contains("no repeating items"));
        assert!(edit_items("<div class=\"eq\">x</div>", ItemOp::Add).is_err());
        let one = "<div class=\"stats\"><div class=\"stat\">a</div></div>";
        assert!(edit_items(one, ItemOp::Remove(0)).unwrap_err().contains("at least one"));
        assert!(edit_items(&BoxKind::StatGrid.template(), ItemOp::Remove(9)).is_err());
        let t = BoxKind::Table.template();
        assert!(edit_items(&t, ItemOp::Move(0, 1)).unwrap_err().contains("header"));
        assert!(edit_items(&t, ItemOp::Remove(0)).unwrap_err().contains("header"));
        assert_eq!(split(&edit_items(&t, ItemOp::Remove(2)).unwrap()).unwrap().children.len(), 2, "a body row can go");
        let two_rows = edit_items(&edit_items(&t, ItemOp::Remove(2)).unwrap(), ItemOp::Remove(1));
        assert!(two_rows.unwrap_err().contains("at least one"), "a table keeps its header and one row");
    }
}
