use crate::{ModelError, parse, to_pretty};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

type Extra = Map<String, Value>;
type Vec3 = [f64; 3];

/// `stage.json`: everything Lythos adds about the 3D side.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StageData {
    /// Schema version.
    pub lythos: u32,
    /// Reference stage, default 1600 x 900.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<StageSize>,
    /// Multiplier on the authored speed, 0.25 to 3.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<f64>,
    /// `{ fade, rise, stagger }`: seconds, px, seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entrance: Option<Value>,
    /// Shot keys in playback order; absent means the engine order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<Vec<String>>,
    /// Scene objects taken out of the deck: no shot shows them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub removed: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shots: Option<IndexMap<String, ShotOverride>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<IndexMap<String, LabelOverride>>,
    /// LaTeX macros: name to expansion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macros: Option<IndexMap<String, String>>,
    /// CSS variables set on `<html>`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vars: Option<IndexMap<String, String>>,
    #[serde(rename = "addLabels", default, skip_serializing_if = "Option::is_none")]
    pub add_labels: Option<Vec<Value>>,
    /// `cut` to arrive at each slide at once; absent, the deck moves as its engine does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl Default for StageData {
    fn default() -> Self {
        Self {
            lythos: 1,
            stage: None,
            camera: None,
            speed: None,
            entrance: None,
            order: None,
            removed: None,
            shots: None,
            labels: None,
            macros: None,
            vars: None,
            add_labels: None,
            extra: Map::new(),
        }
    }
}

impl StageData {
    pub fn parse(s: &str) -> Result<Self, ModelError> {
        let stage: Self = parse("stage.json", s)?;
        if stage.lythos != 1 {
            return Err(ModelError::StageVersion(stage.lythos));
        }
        Ok(stage)
    }

    pub fn to_json(&self) -> Result<String, ModelError> {
        to_pretty("stage.json", self)
    }

    /// An override object left empty is removed, and a `stage.json` left
    /// with only `lythos` is removed from the archive.
    pub fn prune(&mut self) {
        if let Some(shots) = &mut self.shots {
            shots.retain(|_, s| !s.is_empty());
        }
        if self.shots.as_ref().is_some_and(IndexMap::is_empty) {
            self.shots = None;
        }
        if self.labels.as_ref().is_some_and(IndexMap::is_empty) {
            self.labels = None;
        }
        if self.macros.as_ref().is_some_and(IndexMap::is_empty) {
            self.macros = None;
        }
        if self.vars.as_ref().is_some_and(IndexMap::is_empty) {
            self.vars = None;
        }
        if self.add_labels.as_ref().is_some_and(Vec::is_empty) {
            self.add_labels = None;
        }
    }

    /// True when nothing but the schema version remains.
    pub fn is_empty(&self) -> bool {
        let mut c = self.clone();
        c.prune();
        c == StageData::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct StageSize {
    #[serde(flatten)]
    pub extra: Extra,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CamKey {
    #[serde(flatten)]
    pub extra: Extra,
    pub t: f64,
    pub pos: Vec3,
    pub target: Vec3,
    /// `smooth` or `linear`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ease: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CamOverride {
    #[serde(flatten)]
    pub extra: Extra,
    /// `authored` or `keys`.
    pub mode: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keys: Option<Vec<CamKey>>,
    /// Units per second added to `pos` after the last key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drift: Option<Vec3>,
    /// Degrees, default 38.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fov: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Travel {
    #[serde(flatten)]
    pub extra: Extra,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dur: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lift: Option<f64>,
}

/// Overrides for one shot; an absent field means "as the engine authored it".
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ShotOverride {
    /// For shots created in Lythos: the engine shot to copy, or `$empty`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub same: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cam: Option<CamOverride>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shift: Option<f64>,
    #[serde(rename = "shiftY", default, skip_serializing_if = "Option::is_none")]
    pub shift_y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scrim: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inset: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<f64>,
    #[serde(rename = "tOff", default, skip_serializing_if = "Option::is_none")]
    pub t_off: Option<f64>,
    /// `Some(None)` is a JSON `null`, which is meaningful: it clears the stop time.
    #[serde(rename = "tMax", default, deserialize_with = "double_option", skip_serializing_if = "Option::is_none")]
    pub t_max: Option<Option<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub still: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub travel: Option<Travel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poster: Option<f64>,
    /// Skipped when stepping through the deck; the card stays in the file and in the panel.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(flatten)]
    pub extra: Extra,
}

impl ShotOverride {
    pub fn is_empty(&self) -> bool {
        *self == ShotOverride::default()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LabelOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dx: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dy: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hidden: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delay: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cls: Option<String>,
    #[serde(flatten)]
    pub extra: Extra,
}

/// Tell an absent key (`None`) from an explicit `null` (`Some(None)`).
fn double_option<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}
