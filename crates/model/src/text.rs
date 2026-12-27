use crate::{ModelError, parse, to_pretty};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

type Extra = Map<String, Value>;

/// `text.json`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DeckText {
    /// Kept verbatim.
    #[serde(rename = "_how_to_edit", default, skip_serializing_if = "Option::is_none")]
    pub how_to_edit: Option<Vec<String>>,
    pub slides: Vec<Slide>,
    /// Original label string to shown string.
    #[serde(default)]
    pub labels: IndexMap<String, String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl DeckText {
    pub fn parse(s: &str) -> Result<Self, ModelError> {
        parse("text.json", s)
    }

    pub fn to_json(&self) -> Result<String, ModelError> {
        to_pretty("text.json", self)
    }
}

/// One card.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Slide {
    /// 1-based reminder, rewritten on save.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slide: Option<u32>,
    #[serde(default)]
    pub layout: String,
    #[serde(default)]
    pub blocks: Vec<Block>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<String>,
    #[serde(rename = "box", default, skip_serializing_if = "Option::is_none")]
    pub box_: Option<SlideBox>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// A card placement override; each value is a percentage of the stage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SlideBox {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<f64>,
}

/// A block placed freely, outside the card flow; percentages of the stage.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BlockBox {
    pub x: f64,
    pub y: f64,
    pub w: f64,
}

/// Properties any block can carry.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Common<'a> {
    pub id: Option<&'a str>,
    pub cls: Option<&'a str>,
    pub hidden: bool,
}

/// What a block is, decided by the first key present in this order: `tex`, `img`, `tag`, `title`,
/// `text`, `html`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Tex,
    Img,
    Tag,
    Title,
    Text,
    Html,
    /// None of the kind keys: shown as an empty HTML block with a warning marker, kept on save.
    Unknown,
}

/// One element of a card. Field order here is the key order written, which satisfies every
/// example in the spec and the reference deck.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Block {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tex: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub img: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(rename = "box", default, skip_serializing_if = "Option::is_none")]
    pub box_: Option<BlockBox>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub style: Option<IndexMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cls: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub html: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Block {
    pub fn kind(&self) -> Kind {
        if self.tex.is_some() {
            Kind::Tex
        } else if self.img.is_some() {
            Kind::Img
        } else if self.tag.is_some() {
            Kind::Tag
        } else if self.title.is_some() {
            Kind::Title
        } else if self.text.is_some() {
            Kind::Text
        } else if self.html.is_some() {
            Kind::Html
        } else {
            Kind::Unknown
        }
    }

    pub fn common(&self) -> Common<'_> {
        Common { id: self.id.as_deref(), cls: self.cls.as_deref(), hidden: self.hidden.unwrap_or(false) }
    }
}
