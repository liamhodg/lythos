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
mod schema;
pub mod style;
pub mod typed;

use base64::{Engine as _, alphabet, engine::general_purpose};
use serde::Serialize;
use serde_json::Value;

use crate::{EngineError, Result, Session};

pub type Run = fn(&mut Session, &Value) -> Result<Value>;
pub type Enabled = fn(&Session) -> std::result::Result<(), String>;

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: &'static [&'static str],
    pub shortcut: Option<&'static str>,
    /// Parameter help shown by the CLI and automation tools. `?` marks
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
        schema::input(self.id)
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
    (query $($spec:tt)*) => {
        $crate::cmd::CommandSpec { journal: false, undoable: false, ..$crate::cmd::cmd!($($spec)*) }
    };
    (noundo $($spec:tt)*) => {
        $crate::cmd::CommandSpec { undoable: false, ..$crate::cmd::cmd!($($spec)*) }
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

pub fn bad(cmd: &str, msg: impl Into<String>) -> EngineError {
    EngineError::BadParams { cmd: cmd.to_owned(), msg: msg.into() }
}
fn str_of<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a str> {
    str_param(p, key).ok_or_else(|| bad(cmd, format!("`{key}` is required")))
}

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
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct SetUnset {
    pub set: serde_json::Map<String, Value>,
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

    pub fn from_params(p: &Value) -> Self {
        let set = p.get("set").and_then(Value::as_object).cloned().unwrap_or_default();
        let unset =
            p.get("unset").and_then(Value::as_array).map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect()).unwrap_or_default();
        Self { set, unset }
    }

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
        let open = find_command("file.open").expect("open");
        let save = find_command("file.save").expect("save");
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
