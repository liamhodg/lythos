//! Deck export backends: self-contained offline HTML and searchable multi-page PDF.
//!
//! # Architecture
//!
//! `lythos-export` transforms in-memory [`lythos_archive::Archive`] decks and rendered stage
//! stills into portable deliverables without launching a browser itself:
//!
//! - [`html::standalone`] & [`html::extract`]: packs every deck member (including ES modules,
//!   images, and CSS `url()` fonts) into a single double-clickable `.html` file backed by an
//!   inline JSON member table and `standalone.js` virtual `fetch`/module shim, with lossless
//!   round-trip extraction back into Lythos.
//! - [`pdf::build`]: encodes rendered RGB stills in parallel across CPU cores (`Quality::Jpeg` or
//!   `Quality::Lossless`), attaches outline bookmarks, and writes an invisible `/ToUnicode` text
//!   layer supporting Latin-1 plus up to 60 extra Unicode math/Greek glyphs per page.

pub mod html;
pub mod pdf;

/// Standard base64 used in the standalone HTML member table.
pub mod base64 {
    use ::base64::{
        Engine as _,
        engine::general_purpose::{STANDARD, STANDARD_PAD_INDIFFERENT},
    };

    pub fn encode(data: &[u8]) -> String {
        STANDARD.encode(data)
    }

    pub fn decode(s: &str) -> Option<Vec<u8>> {
        if s.bytes().any(|b| b.is_ascii_whitespace()) {
            let compact: Vec<_> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
            return STANDARD_PAD_INDIFFERENT.decode(compact).ok();
        }
        STANDARD_PAD_INDIFFERENT.decode(s).ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn round_trips_every_length() {
            for n in 0..40u8 {
                let data: Vec<u8> = (0..n).map(|i| i.wrapping_mul(37)).collect();
                assert_eq!(decode(&encode(&data)).as_deref(), Some(data.as_slice()), "{n}");
            }
            assert!(decode("Z=m9v").is_none());
            assert!(decode("A").is_none());
            assert_eq!(decode("Zg").as_deref(), Some(&b"f"[..]));
            assert_eq!(encode(b"foobar"), "Zm9vYmFy");
            assert_eq!(decode("Zm9v\nYmFy").as_deref(), Some(&b"foobar"[..]));
        }
    }
}
