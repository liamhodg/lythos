//! What leaves Lythos: a PDF with one still per shot and a text layer behind it, and one HTML
//! file holding the whole deck.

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
