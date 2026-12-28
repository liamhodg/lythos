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
mod typed;
pub use typed::Command;

use base64::{Engine as _, alphabet, engine::general_purpose};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{EngineError, Result, Session};

pub type Run = fn(&mut Session, &Value) -> Result<Value>;
#[derive(Clone, Copy, PartialEq)]
enum Requires {
    Nothing,
    Document,
    Shots,
    Undo,
    Redo,
}

pub struct CommandSpec {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: &'static [&'static str],
    pub shortcut: Option<&'static str>,
    schema: std::sync::LazyLock<Value>,
    requires: Requires,
    run: Run,
    pub undoable: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct CommandInfo {
    pub id: &'static str,
    pub label: &'static str,
    pub menu: Vec<&'static str>,
    pub shortcut: Option<&'static str>,
    pub params: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disabled_reason: Option<String>,
}

impl CommandSpec {
    /// The palette, UI controls, JSON and typed dispatch all use the same
    /// capability check. Raw archive edits remain available for repair.
    pub fn check_enabled(&self, s: &Session) -> std::result::Result<(), String> {
        use Requires::*;
        let doc = s.active();
        match self.requires {
            Nothing => (),
            Undo if doc.is_none_or(|d| d.history.undo.is_empty()) => return Err("nothing to undo".into()),
            Redo if doc.is_none_or(|d| d.history.redo.is_empty()) => return Err("nothing to redo".into()),
            _ if doc.is_none() => return Err("no deck open".into()),
            Shots if doc.is_some_and(|d| d.live.shots.is_empty()) => return Err("the stage has not reported this deck's shots (its engine does not expose them, or it is still starting)".into()),
            _ => (),
        }
        if self.undoable
            && !self.id.starts_with("archive.")
            && let Some(doc) = doc
        {
            doc.check_editable()?;
        }
        Ok(())
    }

    /// The palette, automation and JSON decoder share one immutable schema.
    pub fn input_schema(&self) -> Value {
        self.schema.clone()
    }

    pub(crate) fn run_json(&self, session: &mut Session, params: &Value) -> Result<Value> {
        if !params.is_object() {
            return Err(bad(self.id, "command parameters must be an object"));
        }
        schema::check_fields(params, &self.schema, self.id)?;
        (self.run)(session, params)
    }

    pub fn params_summary(&self) -> String {
        schema::describe_params(&self.schema)
    }

    /// True when `{}` does not satisfy this command's canonical JSON Schema.
    pub fn needs_arguments(&self) -> bool {
        !schema::accepts_empty(&self.schema)
    }

    pub fn info(&self, s: &Session) -> CommandInfo {
        let e = self.check_enabled(s);
        CommandInfo {
            id: self.id,
            label: self.label,
            menu: self.menu.to_vec(),
            shortcut: self.shortcut,
            params: self.params_summary(),
            enabled: e.is_ok(),
            disabled_reason: e.err(),
        }
    }
}

fn cmd(
    id: &'static str,
    label: &'static str,
    menu: &'static [&'static str],
    schema: fn() -> Value,
    run: Run,
) -> CommandSpec {
    CommandSpec {
        id,
        label,
        menu,
        shortcut: None,
        schema: std::sync::LazyLock::new(schema),
        run,
        requires: Requires::Document,
        undoable: true,
    }
}

fn typed<T: typed::TypedCommand>(label: &'static str, menu: &'static [&'static str]) -> CommandSpec {
    cmd(T::ID, label, menu, T::schema, |s, p| T::decode(p)?.run(s))
}

impl CommandSpec {
    fn requires(self, requires: Requires) -> Self {
        Self { requires, ..self }
    }
    fn shortcut(self, key: &'static str) -> Self {
        Self { shortcut: Some(key), ..self }
    }
    fn noundo(self) -> Self {
        Self { undoable: false, ..self }
    }

    /// Headless hosts never receive a page's shot listing.
    pub fn requires_stage(&self) -> bool {
        self.requires == Requires::Shots
    }
}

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

/// Defaults apply only to omitted fields. Decode a present value, including
/// explicit null, according to the type the command actually accepts.
pub(crate) fn optional<'a, T: Deserialize<'a>>(p: &'a Value, key: &str, cmd: &str) -> Result<Option<T>> {
    decode(p.get(key), key, cmd)
}

fn decode<'a, T: Deserialize<'a>>(v: Option<&'a Value>, key: &str, cmd: &str) -> Result<Option<T>> {
    v.map(T::deserialize).transpose().map_err(|e| bad(cmd, format!("invalid `{key}`: {e}")))
}

pub(crate) fn required<'a, T: Deserialize<'a>>(p: &'a Value, key: &str, cmd: &str) -> Result<T> {
    optional(p, key, cmd)?.ok_or_else(|| bad(cmd, format!("`{key}` is required")))
}

fn str_of<'a>(p: &'a Value, key: &str, cmd: &str) -> Result<&'a str> {
    required(p, key, cmd)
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

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SetUnset {
    pub set: serde_json::Map<String, Value>,
    pub unset: Vec<String>,
}

impl SetUnset {
    /// Existing clients retain permissive decoding. Strict clients reject the entire patch.
    pub fn decode(params: &Value, cmd: &str) -> crate::Result<Self> {
        if params.get("strict") == Some(&Value::Bool(true)) {
            if params.get("set").is_some_and(|value| !value.is_object()) {
                return Err(bad(cmd, "set must be an object"));
            }
            if let Some(unset) = params.get("unset") {
                let names = unset.as_array().ok_or_else(|| bad(cmd, "unset must be an array"))?;
                if let Some(index) = names.iter().position(|value| !value.is_string()) {
                    return Err(bad(cmd, format!("unset[{index}] must be a string")));
                }
            }
        }
        Ok(Self::from_params(params))
    }

    pub fn from_params(params: &Value) -> Self {
        let set = params.get("set").and_then(Value::as_object).cloned().unwrap_or_default();
        let unset = params
            .get("unset")
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(|item| item.as_str().map(str::to_owned)).collect())
            .unwrap_or_default();
        Self { set, unset }
    }

    // Preserve set-before-unset order. A JSON null is a value, distinct from removal.
    fn fields(&self) -> impl Iterator<Item = (&str, Option<&Value>)> {
        self.set.iter().map(|(k, v)| (k.as_str(), Some(v))).chain(self.unset.iter().map(|k| (k.as_str(), None)))
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty() && self.unset.is_empty()
    }
}

pub fn base64_encode(data: &[u8]) -> String {
    general_purpose::STANDARD.encode(data)
}

pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    // Commands accept mixed standard/URL alphabets, optional padding and line breaks.
    // Preserve legacy trailing bits, but reject a lone symbol or data after padding.
    const DECODER: general_purpose::GeneralPurpose = general_purpose::GeneralPurpose::new(
        &alphabet::STANDARD,
        general_purpose::NO_PAD.with_decode_allow_trailing_bits(true),
    );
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
        for (input, expected) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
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
    fn palette_eligibility_is_derived_directly_from_the_canonical_schema() {
        let open = find_command("file.open").expect("open");
        let save = find_command("file.save").expect("save");
        let prune = find_command("stage.prune").expect("prune");
        let undo = find_command("edit.undo").expect("undo");
        assert!(open.needs_arguments());
        assert!(!save.needs_arguments());
        assert!(prune.needs_arguments());
        assert!(!undo.needs_arguments());
        assert_eq!(undo.params_summary(), "{}");
        assert!(open.params_summary().contains("path: string"));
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
