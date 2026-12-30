//! The fonts and the CGROM window.
//!
//! The built-in 8×16 glyphs are produced by `tools/make_ank_font.rs`. They are not a
//! CGROM image. Bit 7 of each row is the leftmost pixel, matching the ANK
//! layout in `spec/layout/cgrom.yaml` (16 bytes per code).

mod cgrom;
mod ipl;
mod tvram;

pub use cgrom::{
    font_log_line, font_window, load_user_cgrom, log_line, CgromError, CgromImage, FontSource,
    FontWindow, MissingShapes, CGROM_BYTES,
};
pub use ipl::{identify_ipl, sha256_hex, IplIdentity, IOCS_ENTRY, IPL_IMAGE_BYTES};
pub use tvram::{cells_from_stdout, read_ank};

/// 256 glyphs, 16 bytes each.
pub const ANK_8X16: &[u8] = include_bytes!("../../../assets/fonts/xnr-ank-8x16.bin");

pub const GLYPH_BYTES: usize = 16;

pub fn glyph(code: u8) -> &'static [u8] {
    let start = usize::from(code) * GLYPH_BYTES;
    &ANK_8X16[start..start + GLYPH_BYTES]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ink(code: u8) -> bool {
        glyph(code).iter().any(|b| *b != 0)
    }

    #[test]
    fn file_covers_every_byte_code() {
        assert_eq!(ANK_8X16.len(), 256 * GLYPH_BYTES);
    }

    #[test]
    fn ascii_letters_are_drawn_and_distinct() {
        assert!(ink(b'A'));
        assert!(ink(b'a'));
        assert_ne!(glyph(b'A'), glyph(b'a'));
        assert_ne!(glyph(b'A'), glyph(b'B'));
        assert!(!ink(b' '));
        assert_eq!(glyph(b'0').len(), GLYPH_BYTES);
    }

    #[test]
    fn halfwidth_kana_are_drawn_and_distinct() {
        assert!(ink(0xA1));
        assert!(ink(0xDF));
        assert_ne!(glyph(0xB1), glyph(0xB2));
    }

    #[test]
    fn a_missing_code_is_a_filled_block() {
        assert_eq!(glyph(0x00), &[0xFF; 16]);
        assert_eq!(glyph(0x80), &[0xFF; 16]);
    }
}
