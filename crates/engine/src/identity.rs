//! Handles are valid for a single document revision. Opening a legacy deck
//! requires no changes to its member bytes or stored IDs.
use crate::{DocState, EditContext, EngineError, Result};
use serde::{Deserialize, Serialize};

macro_rules! scalar {
    ($name:ident,$repr:ty) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name($repr);
        impl $name {
            pub const fn new(value: $repr) -> Self {
                Self(value)
            }
            pub const fn get(self) -> $repr {
                self.0
            }
        }
    };
}
scalar!(DocumentId, u64);
scalar!(Revision, u64);
scalar!(SlideIndex, usize);
scalar!(BlockIndex, usize);
scalar!(ShotIndex, usize);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlideId {
    context: EditContext,
    index: SlideIndex,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlockId {
    slide: SlideId,
    index: BlockIndex,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShotId {
    context: EditContext,
    key: String,
}

impl ShotId {
    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn context(&self) -> EditContext {
        self.context
    }
}
impl BlockId {
    pub fn context(self) -> EditContext {
        self.slide.context
    }
    pub fn position(self) -> (SlideIndex, BlockIndex) {
        (self.slide.index, self.index)
    }
}

impl DocState {
    pub fn slide_id(&self, index: SlideIndex) -> Option<SlideId> {
        self.slide(index.get())?;
        Some(SlideId { context: self.context(), index })
    }

    pub fn shot_id(&self, index: ShotIndex) -> Option<ShotId> {
        let key = self.live.shots.get(index.get())?.key.clone();
        Some(ShotId { context: self.context(), key })
    }

    /// A shot can share a slide with another shot. Only a slide owns blocks.
    ///
    /// ```
    /// use lythos_engine::{BlockIndex,DocState,SlideId};
    /// fn first(doc:&DocState, slide:SlideId) {
    ///     let _ = doc.block_id(slide,BlockIndex::new(0));
    /// }
    /// ```
    ///
    /// ```compile_fail,E0308
    /// use lythos_engine::{BlockIndex,DocState,ShotId};
    /// fn first(doc:&DocState, slide:ShotId) {
    ///     let _ = doc.block_id(slide,BlockIndex::new(0));
    /// }
    /// ```
    pub fn block_id(&self, slide: SlideId, index: BlockIndex) -> Option<BlockId> {
        if slide.context != self.context() {
            return None;
        }
        self.block(slide.index.get(), index.get())?;
        Some(BlockId { slide, index })
    }

    pub fn read_block(&self, id: BlockId) -> Result<&lythos_model::Block> {
        if id.context() != self.context() {
            return Err(EngineError::Stale);
        }
        self.block(id.slide.index.get(), id.index.get()).ok_or(EngineError::Stale)
    }
}
