//! The command registry. Every action has a stable id and JSON parameters; the ribbon, shortcuts,
//! the command search, the CLI, the control channel and MCP all run them through
//! [`Session::execute`].

pub mod block;
pub mod edit;
pub mod equation;
pub mod export;
pub mod file;
pub mod inspect;
pub mod labels;
pub mod layout;
pub mod nav;
pub mod scene;
pub mod style;

use base64::{Engine as _, alphabet, engine::general_purpose};
use serde::Serialize;
use serde_json::Value;

use crate::{EngineError, Result, Session};

pub type Run = fn(&mut Session, &Value) -> Result<Value>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    /// Where it lives: `["Home", "Font"]` (ribbon tab and group) or `["Arrange"]` (menu).
    pub menu: &'static [&'static str],
    pub shortcut: Option<&'static str>,
    /// The parameters as `describe` and `commands` show them, read by [`parse_params`]: `?` marks
    /// an optional key, a spaced ` | ` separates alternative sets of keys (so alternative values
    /// are written unspaced, `ms|null`), `(…)` is a remark and `→` starts the answer.
    pub params: &'static str,
    pub enabled: Enabled,
    pub run: Run,
    pub journal: bool,
    pub undoable: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: Vec<&'static str>,
    pub shortcut: Option<&'static str>,
    pub params: &'static str,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

impl CommandSpec {
    pub fn input_schema(&self) -> Value {
        match self.id {
            "block.text" => block::SetBlockText::schema(),
            "camera.edit" => scene::CameraEdit::schema(),
            _ => serde_json::json!({"type":"object","additionalProperties":true}),
        }
    }

    pub fn info(&self, s: &Session) -> CommandInfo {
        let e = (self.enabled)(s);
        CommandInfo {
            id: self.id,
            label: self.label,
            menu: self.menu.to_vec(),
            shortcut: self.shortcut,
            params: self.params,
            enabled: e.is_ok(),
            disabled_reason: e.err(),
        }
    }
}

pub fn always(_: &Session) -> std::result::Result<(), String> {
    Ok(())
}
pub fn has_doc(s: &Session) -> std::result::Result<(), String> {
    s.active().map(|_| ()).ok_or_else(|| "no deck open".into())
}
/// A deck whose page has reported its shots.
pub fn has_shots(s: &Session) -> std::result::Result<(), String> {
    has_doc(s)?;
    if s.active().is_some_and(|d| !d.live.shots.is_empty()) {
        Ok(())
    } else {
        Err("the stage has not reported this deck's shots (its engine does not expose them, or it is still starting)".into())
    }
}
pub fn can_undo(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| !d.history.undo.is_empty()) { Ok(()) } else { Err("nothing to undo".into()) }
}
pub fn can_redo(s: &Session) -> std::result::Result<(), String> {
    if s.active().is_some_and(|d| !d.history.redo.is_empty()) { Ok(()) } else { Err("nothing to redo".into()) }
}

macro_rules! cmd {
    ($id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        $crate::cmd::CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run, journal: true, undoable: true }
    };
    (query $id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        $crate::cmd::CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run, journal: false, undoable: false }
    };
    (noundo $id:literal, $label:literal, [$($m:literal),*], $sc:expr, $params:literal, $en:expr, $run:expr) => {
        $crate::cmd::CommandSpec { id: $id, label: $label, menu: &[$($m),*], shortcut: $sc, params: $params, enabled: $en, run: $run, journal: true, undoable: false }
    };
}
pub(crate) use cmd;

pub fn command_specs() -> &'static [CommandSpec] {
    static SPECS: std::sync::OnceLock<Vec<CommandSpec>> = std::sync::OnceLock::new();
    SPECS.get_or_init(|| {
        let mut v = Vec::new();
        v.extend(file::specs());
        v.extend(edit::specs());
        v.extend(block::specs());
        v.extend(layout::specs());
        v.extend(style::specs());
        v.extend(labels::specs());
        v.extend(equation::specs());
        v.extend(export::specs());
        v.extend(scene::specs());
        v.extend(inspect::specs());
        v.extend(nav::specs());
        v
    })
}

pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    command_specs().iter().find(|c| c.id == id)
}

pub fn param_keys(doc: &str) -> std::result::Result<Vec<&str>, String> {
    let mut keys = vec![];
    for p in parse_params(doc)? {
        if !keys.contains(&p.name) {
            keys.push(p.name);
        }
    }
    Ok(keys)
}

#[derive(Debug, PartialEq)]
pub struct Param<'a> {
    pub name: &'a str,
    pub optional: bool,
    /// What the doc says of it: its values, unit or remark (`rect|roundRect|…`, `[x,y,w,h] pt`).
    pub about: &'a str,
    /// An alternative to the parameter before it in the same object (`color? | none?`).
    pub or: bool,
    /// Which of the doc's alternative objects it belongs to: `{index} | {id}` puts id in object 1.
    pub object: usize,
}

/// The top-level parameters of a params doc: `{preset, rect?: [x,y,w,h] pt} | {id}` gives preset,
/// rect (optional, `[x,y,w,h] pt`) and id (in the second object). Text after `→` is the result
/// and is skipped. Errs where the doc strays from that grammar.
pub fn parse_params(doc: &str) -> std::result::Result<Vec<Param<'_>>, String> {
    let doc = doc.split('→').next().unwrap_or_default();
    let mut params: Vec<Param> = vec![];
    let mut open: Vec<char> = vec![];
    let mut expect_key = false;
    let mut or = false;
    let mut objects: usize = 0;
    let mut about_from: Option<usize> = None;
    let mut chars = doc.char_indices().peekable();
    let mut prev = ' ';
    fn end_about<'a>(doc: &'a str, params: &mut [Param<'a>], from: &mut Option<usize>, to: usize) {
        if let (Some(f), Some(p)) = (from.take(), params.last_mut()) {
            p.about = doc.get(f..to).unwrap_or_default().trim();
        }
    }
    while let Some((i, c)) = chars.next() {
        let in_object = open == ['{'];
        match c {
            '{' | '[' | '(' => {
                open.push(c);
                if open == ['{'] {
                    expect_key = true;
                    objects += 1;
                    or = false;
                }
            }
            '}' | ']' | ')' => {
                if in_object {
                    end_about(doc, &mut params, &mut about_from, i);
                }
                open.pop();
            }
            ',' if in_object => {
                end_about(doc, &mut params, &mut about_from, i);
                expect_key = true;
            }
            '|' if in_object && prev == ' ' && chars.peek().is_some_and(|(_, n)| *n == ' ') => {
                end_about(doc, &mut params, &mut about_from, i);
                expect_key = true;
                or = true;
            }
            c if in_object && expect_key && (c.is_ascii_alphabetic() || c == '_') => {
                let mut end = i + c.len_utf8();
                while let Some((j, n)) = chars.peek().copied().filter(|(_, n)| n.is_ascii_alphanumeric() || *n == '_') {
                    end = j + n.len_utf8();
                    chars.next();
                }
                let after = doc.get(end..).unwrap_or_default();
                let rest = after.trim_start_matches('?').trim_start();
                let at = doc.len() - rest.len();
                about_from = match rest.chars().next() {
                    Some(':') => Some(at + 1),
                    Some('(') => Some(at),
                    Some(',' | '}' | '|') => None,
                    _ => return Err(format!("`{}` is followed by `{}`", &doc[i..end], rest.chars().take(12).collect::<String>())),
                };
                params.push(Param { name: &doc[i..end], optional: after.starts_with('?'), about: "", or, object: objects.saturating_sub(1) });
                or = false;
                expect_key = false;
            }
            c if in_object && expect_key && !c.is_whitespace() => return Err(format!("expected a key at `{}`", &doc[i..])),
            _ => {}
        }
        prev = c;
    }
    Ok(params)
}

// ---------- param helpers ----------

/// Parameter error for command `cmd`.
pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_owned(), msg: msg.into() }
}
fn str_of<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a str> {
    str_param(p, key).ok_or_else(|| bad(cmd, format!("`{key}` is required")))
}

/// Generate a six-character suffix and try again if the deck already uses the ID.
fn unique_id(prefix: &str, seed: u64, taken: impl Fn(&str) -> bool) -> String {
    const ALPHA: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407) | 1;
    loop {
        let mut id = String::from(prefix);
        for _ in 0..6 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            id.push(char::from(ALPHA[(x % ALPHA.len() as u64) as usize]));
        }
        if !taken(&id) {
            return id;
        }
    }
}

pub fn f64_param(p: &Value, key: &str) -> Option<f64> {
    p.get(key).and_then(Value::as_f64).filter(|v| v.is_finite())
}
pub fn f64_or(p: &Value, key: &str, default: f64) -> f64 {
    f64_param(p, key).unwrap_or(default)
}
pub fn bool_param(p: &Value, key: &str) -> Option<bool> {
    p.get(key).and_then(Value::as_bool)
}
pub fn bool_or(p: &Value, key: &str, default: bool) -> bool {
    bool_param(p, key).unwrap_or(default)
}
pub fn str_param<'a>(p: &'a Value, key: &str) -> Option<&'a str> {
    p.get(key).and_then(Value::as_str)
}
pub fn usize_param(p: &Value, key: &str) -> Option<usize> {
    p.get(key).and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok())
}
/// An index param: `Ok(None)` when absent (callers may fall back to the selection), `Err` when
/// present but not a valid index (negative, non-integer), so a bad index never acts on the selection.
pub fn opt_usize_param(p: &Value, key: &str, cmd: &str) -> Result<Option<usize>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().and_then(|v| usize::try_from(v).ok()).map(Some).ok_or_else(|| bad(cmd, format!("`{key}` is not a valid index: {v}"))),
    }
}
pub fn with_param(p: &Value, key: &str, v: Value) -> Value {
    let mut m = p.as_object().cloned().unwrap_or_default();
    m.insert(key.to_string(), v);
    Value::Object(m)
}

/// Typed representation of the `{ set, unset }` property patch shared by block, style, shot, and
/// 3D label mutation commands.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetUnset {
    /// Key-value pairs to assign or overwrite.
    pub set: serde_json::Map<String, Value>,
    /// Property keys to remove.
    pub unset: Vec<String>,
}

impl SetUnset {
    /// Existing clients retain permissive decoding. Strict clients reject the entire patch.
    pub fn decode(p: &Value, cmd: &str) -> crate::Result<Self> {
        if p.get("strict") == Some(&Value::Bool(true)) {
            if p.get("set").is_some_and(|v| !v.is_object()) {
                return Err(bad(cmd, "set must be an object"));
            }
            if let Some(unset) = p.get("unset") {
                let names = unset.as_array().ok_or_else(|| bad(cmd, "unset must be an array"))?;
                if let Some(i) = names.iter().position(|v| !v.is_string()) {
                    return Err(bad(cmd, format!("unset[{i}] must be a string")));
                }
            }
        }
        Ok(Self::from_params(p))
    }

    /// Extract `set` (JSON object) and `unset` (JSON array of strings) from command parameters.
    pub fn from_params(p: &Value) -> Self {
        let set = p.get("set").and_then(Value::as_object).cloned().unwrap_or_default();
        let unset =
            p.get("unset").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        Self { set, unset }
    }

    /// True when neither `set` nor `unset` specifies any changes.
    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.unset.is_empty()
    }
}

/// The command palette runs a command with `{}`. True when the params doc names a value that
/// call would have to supply (`path`, `rows`, `path? | data`), so the palette must not offer it.
/// A name ending in `?` is optional. Text after `→` is the result, not an input.
pub fn needs_arguments(params: &str) -> bool {
    let input = params.split('→').next().unwrap_or(params);
    let Some((_, fields)) = input.split_once('{') else { return false };
    let fields = fields.split('}').next().unwrap_or_default();
    // Ignore commas in tuple descriptions, array shapes and quoted examples.
    let mut depth = 0usize;
    let mut quoted = false;
    let separator = |c| {
        match c {
            '"' => quoted = !quoted,
            '[' | '(' if !quoted => depth += 1,
            ']' | ')' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
        c == ',' && !quoted && depth == 0
    };
    fields.split(separator).any(|field| field.split(" | ").any(|alt| param_optional(alt) == Some(false)))
}

/// `Some(true)` when `alt` starts with an optional parameter name, `Some(false)` when required.
fn param_optional(alt: &str) -> Option<bool> {
    let alt = alt.trim();
    if !alt.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return None;
    }
    let rest = alt.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '_').trim_start();
    if rest.starts_with('?') {
        Some(true)
    } else if rest.is_empty() || rest.starts_with(':') {
        Some(false)
    } else {
        None
    }
}

/// Base64 (standard alphabet) for binary payloads in JSON params and results.
pub fn base64_encode(data: &[u8]) -> String {
    general_purpose::STANDARD.encode(data)
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    // Commands accept mixed standard/URL alphabets, optional padding and line breaks.
    // Preserve legacy trailing bits, but reject a lone symbol or data after padding.
    const DECODER: general_purpose::GeneralPurpose =
        general_purpose::GeneralPurpose::new(&alphabet::STANDARD, general_purpose::NO_PAD.with_decode_allow_trailing_bits(true));
    let data = s.split_once("base64,").map_or(s, |(_, data)| data);
    if !data.contains(['-', '_', ' ', '\n', '\r']) {
        return DECODER.decode(data.trim_end_matches('=')).ok();
    }
    let normalised: String = data
        .chars()
        .filter_map(|c| match c {
            ' ' | '\n' | '\r' => None,
            '-' => Some('+'),
            '_' => Some('/'),
            _ => Some(c),
        })
        .collect();
    DECODER.decode(normalised.trim_end_matches('=')).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_rejects_invalid_characters_and_accepts_whitespace_and_data_urls() {
        assert_eq!(base64_decode(""), Some(Vec::new()));
        assert_eq!(base64_decode("="), Some(Vec::new()));
        assert_eq!(base64_decode("Zg== \r\n=="), Some(b"f".to_vec()));
        assert_eq!(base64_decode("+_8="), Some(vec![0xfb, 0xff]));
        assert_eq!(base64_decode("data:text/plain;base64,Zm9v"), Some(b"foo".to_vec()));
        for bad in ["Zg==A", "A", "AAAAA", "Z=m9v", "Zm9v\t", "Zm9v!"] {
            assert!(base64_decode(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn shared_encoder_preserves_rfc4648_and_all_byte_remainders() {
        for (input, expected) in
            [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg=="), ("fooba", "Zm9vYmE="), ("foobar", "Zm9vYmFy")]
        {
            assert_eq!(base64_encode(input.as_bytes()), expected);
        }
        // The decoder accepts both alphabets, so pin the standard one explicitly.
        assert_eq!(base64_encode(&[0xfb, 0xff]), "+/8=");
        let all: Vec<u8> = (0..=255).cycle().take(513).collect();
        for len in 0..=all.len() {
            let encoded = base64_encode(&all[..len]);
            assert_eq!(encoded.len(), len.div_ceil(3) * 4);
            assert_eq!(encoded.bytes().rev().take_while(|b| *b == b'=').count(), (3 - len % 3) % 3);
            assert_eq!(base64_decode(&encoded).as_deref(), Some(&all[..len]));
        }
    }

    #[test]
    fn base64_rejects_a_single_character_tail() {
        for (encoded, decoded) in [
            ("", b"".as_slice()),
            ("Zg==", b"f"),
            ("Zg", b"f"),
            ("Zm8=", b"fo"),
            ("Zm8", b"fo"),
            (" Zm9v \r\n", b"foo"),
            ("data:text/plain;base64,Zm9v", b"foo"),
            ("+/8=", &[0xfb, 0xff]),
            ("-_8=", &[0xfb, 0xff]),
        ] {
            assert_eq!(base64_decode(encoded).as_deref(), Some(decoded), "{encoded:?}");
        }
        for encoded in ["A", "AAAAA", "Zm9vZ", " Zm9vZ \r\n", "data:text/plain;base64,Z"] {
            assert!(base64_decode(encoded).is_none(), "{encoded:?}");
        }
    }

    #[test]
    fn base64_rejects_data_after_padding() {
        assert_eq!(base64_decode("Zg== \r\n=="), Some(b"f".to_vec()));
        for encoded in ["Zg==A", "Zg== Zm8=", "Zm8=A", "=Zg", "Zg==\r\nA", "data:text/plain;base64,Zg==A"] {
            assert!(base64_decode(encoded).is_none(), "{encoded:?}");
        }
    }

    #[test]
    fn the_palette_skips_a_command_that_needs_a_value() {
        assert!(needs_arguments("{path}"));
        assert!(needs_arguments("{shot}"));
        assert!(needs_arguments("{path, format: html|zip|folder, shot?: index}"));
        assert!(needs_arguments("{path? | data: base64, name?, box?}"));
        assert!(needs_arguments("{target, html}"));
        assert!(needs_arguments("{axis: horizontal|vertical, targets?}"));
        assert!(needs_arguments("{value}"));
        assert!(!needs_arguments("{}"));
        assert!(!needs_arguments("{on?: bool}"));
        assert!(!needs_arguments("{template?: name, size?: [w,h], blank?: bool}"));
        assert!(!needs_arguments("{key?: one entry, else all}"));
        assert!(!needs_arguments("{still?: bool (default: toggle), key?}"));
        assert!(!needs_arguments("{} → [{id, label}]"));
        assert!(!needs_arguments("{title?, notes?} → properties"));
        assert!(!needs_arguments("{shots?: [index] | \"1-3,5\", includeHidden?}"));
        let open = command_specs().iter().find(|c| c.id == "file.open").expect("open");
        let save = command_specs().iter().find(|c| c.id == "file.save").expect("save");
        assert!(needs_arguments(open.params));
        assert!(!needs_arguments(save.params));
    }

    #[test]
    fn set_unset_extracts_object_and_string_keys() {
        use serde_json::json;

        assert!(SetUnset::from_params(&json!({})).is_empty());
        assert!(SetUnset::from_params(&json!({ "set": "not-an-object", "unset": [1, true, null] })).is_empty());

        let patch = SetUnset::from_params(&json!({
            "set": { "color": "#fff", "size": 18 },
            "unset": ["font", 42, "shadow"]
        }));
        assert!(!patch.is_empty());
        assert_eq!(patch.set.get("color"), Some(&json!("#fff")));
        assert_eq!(patch.set.get("size"), Some(&json!(18)));
        assert_eq!(patch.unset, vec!["font", "shadow"]);
    }
}
