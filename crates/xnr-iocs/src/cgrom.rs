//! The three font sources of FONT-001 and the CGROM window they fill.
//!
//! A user's CGROM stays on the user's path and is not copied into the
//! repository. The log line carries the SHA-256 and the length, not the path.

use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

/// `spec/layout/cgrom.yaml`: `$F00000` region, 786432 bytes.
pub const CGROM_BYTES: u64 = 786_432;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CgromImage {
    pub bytes: Vec<u8>,
    /// Lowercase hex, 64 characters.
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CgromError {
    Unreadable,
    /// The file is not a baseline CGROM image.
    WrongSize {
        bytes: u64,
    },
}

pub fn load_user_cgrom(path: &Path) -> Result<CgromImage, CgromError> {
    let bytes = fs::read(path).map_err(|_| CgromError::Unreadable)?;
    let len = bytes.len() as u64;
    if len != CGROM_BYTES {
        return Err(CgromError::WrongSize { bytes: len });
    }
    let digest = Sha256::digest(&bytes);
    Ok(CgromImage {
        bytes,
        sha256: hex(&digest),
    })
}

/// One log record. It has no host path.
pub fn log_line(image: &CgromImage) -> String {
    format!("cgrom sha256={} bytes={}", image.sha256, image.bytes.len())
}

/// Where the shapes come from. The order is that of FONT-001: a user's CGROM
/// when there is one, else the compatible fonts.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum FontSource {
    /// (a) A CGROM image the user owns.
    User(CgromImage),
    /// (b) Free fonts in the layout of the CGROM, `assets/fonts/compat16` and
    /// `compat24`.
    #[default]
    Compatible,
    /// (c) The 8×16 ASCII and katakana drawn for XNR. Nothing else has a shape.
    Minimal,
}

impl FontSource {
    /// A CGROM image that is already in memory.
    pub fn user(bytes: Vec<u8>) -> Self {
        let sha256 = hex(&Sha256::digest(&bytes));
        Self::User(CgromImage { bytes, sha256 })
    }
}

/// A CGROM window and which of its glyphs are substitutes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontWindow {
    pub bytes: Vec<u8>,
    pub missing: MissingShapes,
}

/// Codes whose glyph in the window is the filled block (FONT-002).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MissingShapes {
    /// Single-byte codes without a shape of their own.
    pub narrow: Vec<u8>,
    /// Only the 8×16 size has shapes at all.
    pub only_narrow_16: bool,
}

/// 16 dots, up to `$3B800` of the window. Shinonome Gothic 16, public domain.
const COMPATIBLE_16: &[u8] = include_bytes!("../../../assets/fonts/compat16/glyphs.bin");
/// 24 dots, from `$3B800` on. KH Dot Hibiya 24 converted, SIL OFL 1.1.
const COMPATIBLE_24: &[u8] = include_bytes!("../../../assets/fonts/compat24/glyphs.bin");

/// `$01`–`$1F` are pictures of the control codes in the machine. The free
/// fonts have none.
const CONTROL_PICTURES: std::ops::Range<u8> = 0x01..0x20;

pub fn font_window(source: FontSource) -> FontWindow {
    match source {
        FontSource::User(image) => FontWindow {
            bytes: image.bytes,
            missing: MissingShapes::default(),
        },
        FontSource::Compatible => {
            let mut bytes = [COMPATIBLE_16, COMPATIBLE_24].concat();
            bytes.resize(CGROM_BYTES as usize, 0);
            FontWindow {
                bytes,
                missing: MissingShapes {
                    narrow: CONTROL_PICTURES.collect(),
                    only_narrow_16: false,
                },
            }
        }
        FontSource::Minimal => {
            let mut bytes = vec![0xFF; CGROM_BYTES as usize];
            // The narrow shapes of 12 dots have two bytes on a line, and the
            // last four bits are not theirs.
            for pair in bytes[0x3_B800..0x4_0000].chunks_mut(2) {
                pair[1] = 0xF0;
            }
            let start = 0x3_A800;
            bytes[start..start + crate::ANK_8X16.len()].copy_from_slice(crate::ANK_8X16);
            let narrow = (0..=255)
                .filter(|code| crate::glyph(*code).iter().all(|byte| *byte == 0xFF))
                .collect();
            FontWindow {
                bytes,
                missing: MissingShapes {
                    narrow,
                    only_narrow_16: true,
                },
            }
        }
    }
}

/// One log record for the window a run uses.
pub fn font_log_line(source: &FontSource, window: &FontWindow) -> String {
    let name = match source {
        FontSource::User(image) => return log_line(image),
        FontSource::Compatible => "compat",
        FontSource::Minimal => "minimal",
    };
    format!("font {name} sha256={}", hex(&Sha256::digest(&window.bytes)))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(DIGITS[(byte >> 4) as usize] as char);
        out.push(DIGITS[(byte & 0x0F) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_a_file_that_is_not_a_cgrom() {
        let path = std::env::temp_dir().join("xnr-cgrom-short.bin");
        fs::write(&path, [1, 2, 3]).unwrap();
        let err = load_user_cgrom(&path).unwrap_err();
        let _ = fs::remove_file(&path);
        assert_eq!(err, CgromError::WrongSize { bytes: 3 });
    }

    #[test]
    fn hash_is_logged_without_the_path() {
        let path = std::env::temp_dir().join("xnr-cgrom-full.bin");
        let body = vec![0x5A; CGROM_BYTES as usize];
        fs::write(&path, &body).unwrap();
        let image = load_user_cgrom(&path).unwrap();
        let _ = fs::remove_file(&path);

        assert_eq!(image.bytes.len() as u64, CGROM_BYTES);
        assert_eq!(image.sha256.len(), 64);
        assert!(image.sha256.chars().all(|c| c.is_ascii_hexdigit()));
        let again = Sha256::digest(&body);
        assert_eq!(image.sha256, hex(&again));

        let line = log_line(&image);
        let path_text = path.display().to_string();
        assert!(!line.contains(&path_text));
        assert!(!line.contains('\\'));
        assert!(!line.contains(':'));
        assert!(line.contains(&image.sha256));
    }

    #[test]
    fn a_missing_file_is_unreadable() {
        let path = std::env::temp_dir().join("xnr-cgrom-missing.bin");
        let _ = fs::remove_file(&path);
        assert_eq!(load_user_cgrom(&path), Err(CgromError::Unreadable));
    }

    #[test]
    fn the_minimal_window_places_the_authored_glyph_and_records_the_block() {
        let window = font_window(FontSource::Minimal);
        assert_eq!(window.bytes.len() as u64, CGROM_BYTES);
        assert!(window.missing.only_narrow_16);
        let at = 0x3_A800 + usize::from(b'A') * 16;
        assert_eq!(&window.bytes[at..at + 16], crate::glyph(b'A'));
        assert!(window.missing.narrow.contains(&0x00));
        assert!(!window.missing.narrow.contains(&b'A'));
        assert!(!window.missing.narrow.contains(&b' '));
    }

    /// Every character of JIS X 0208-1983 has a shape in both sizes, and the
    /// glyphs that are recorded as missing are the filled block.
    #[test]
    fn the_compatible_window_is_complete_but_for_the_control_pictures() {
        let window = font_window(FontSource::default());
        assert_eq!(window.bytes.len() as u64, CGROM_BYTES);
        for (base, bytes) in [(0, 32), (0x4_0000, 72)] {
            let cells = window.bytes[base..base + 77 * 94 * bytes].chunks(bytes);
            let drawn = cells.filter(|cell| cell.iter().any(|byte| *byte != 0));
            // 6,877 characters, and the first is a space.
            assert_eq!(drawn.count(), 6_876);
        }
        for code in 1..=255u8 {
            let block = [(0x3_A000, 8), (0x3_A800, 16)].iter().all(|(base, bytes)| {
                let at = base + usize::from(code) * bytes;
                window.bytes[at..at + bytes]
                    .iter()
                    .all(|byte| *byte == 0xFF)
            });
            assert_eq!(block, window.missing.narrow.contains(&code), "{code:02X}");
        }
    }

    #[test]
    fn the_log_names_the_font_and_its_hash() {
        let source = FontSource::Compatible;
        let line = font_log_line(&source, &font_window(source.clone()));
        assert!(line.starts_with("font compat sha256="), "{line}");
        assert_eq!(line.len(), "font compat sha256=".len() + 64);
    }
}
