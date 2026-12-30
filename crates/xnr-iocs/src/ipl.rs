//! IPLROM 1.1 identity for the M1 IOCS gate (ABI-003).
//!
//! The hash, the eight bytes at `$FF0008`, the prologue at `$FF1E10`, and the
//! `LEA` that names that address all have to match. Any miss means the caller
//! has no entry to replace.

use sha2::{Digest, Sha256};

/// 131072 bytes, `$FE0000`–`$FFFFFF`.
pub const IPL_IMAGE_BYTES: usize = 131_072;

/// File offset of guest `$FF0008`.
const VERSION_OFF: usize = 0x1_0008;

/// `MOVE.L #$11910111,D0` / `RTS`. Version 1.1, date 1991-01-11.
const VERSION: [u8; 8] = [0x20, 0x3C, 0x11, 0x91, 0x01, 0x11, 0x4E, 0x75];

/// File offset of the measured TRAP #15 entry `$FF1E10`.
const ENTRY_OFF: usize = 0x1_1E10;

/// `MOVEM.L A0,-(A7)`, the first instruction of that entry.
const PROLOGUE: [u8; 4] = [0x48, 0xE7, 0x00, 0x80];

/// `LEA.L $FF1E10,A0`.
const ENTRY_LEA: [u8; 6] = [0x41, 0xF9, 0x00, 0xFF, 0x1E, 0x10];

/// SHA-256 of `IPLROMXV.DAT`, the reference IPLROM 1.1 image.
const SHA256: &str = "743436ba571b73ba7d9e12cde2767d05f2885e1ec275fbc3cd0904994675b79a";

/// Guest address of the default IOCS entry. Valid only inside [`IplIdentity`].
pub const IOCS_ENTRY: u32 = 0x00FF_1E10;

/// A ROM image that passed every check above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IplIdentity {
    pub sha256: String,
    pub version: [u8; 8],
    pub iocs_entry: u32,
}

/// Identify the reference IPL. `None` means the gateway must not replace IOCS.
pub fn identify_ipl(image: &[u8]) -> Option<IplIdentity> {
    if image.len() != IPL_IMAGE_BYTES {
        return None;
    }
    if image.get(VERSION_OFF..VERSION_OFF + VERSION.len()) != Some(&VERSION) {
        return None;
    }
    if image.get(ENTRY_OFF..ENTRY_OFF + PROLOGUE.len()) != Some(&PROLOGUE) {
        return None;
    }
    if !contains(image, &ENTRY_LEA) {
        return None;
    }
    let digest = sha256_hex(image);
    if digest != SHA256 {
        return None;
    }
    Some(IplIdentity {
        sha256: digest,
        version: VERSION,
        iocs_entry: IOCS_ENTRY,
    })
}

/// Lowercase SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn contains(image: &[u8], needle: &[u8]) -> bool {
    image.windows(needle.len()).any(|window| window == needle)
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

    fn lookalike() -> Vec<u8> {
        let mut image = vec![0u8; IPL_IMAGE_BYTES];
        image[VERSION_OFF..VERSION_OFF + VERSION.len()].copy_from_slice(&VERSION);
        image[ENTRY_OFF..ENTRY_OFF + PROLOGUE.len()].copy_from_slice(&PROLOGUE);
        image[0x200..0x200 + ENTRY_LEA.len()].copy_from_slice(&ENTRY_LEA);
        image
    }

    #[test]
    fn a_short_image_is_not_the_reference() {
        assert!(identify_ipl(&[]).is_none());
        assert!(identify_ipl(&[0u8; 16]).is_none());
    }

    #[test]
    fn version_bytes_without_the_hash_are_not_enough() {
        assert!(identify_ipl(&lookalike()).is_none());
    }

    #[test]
    fn the_reference_file_names_the_measured_entry() {
        let path =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../keropi/IPLROMXV.DAT");
        let Ok(image) = std::fs::read(&path) else {
            eprintln!("skip: IPL image is not present");
            return;
        };
        let found = identify_ipl(&image).expect("reference IPL");
        assert_eq!(found.sha256, SHA256);
        assert_eq!(found.version, VERSION);
        assert_eq!(found.iocs_entry, IOCS_ENTRY);
        let mut flipped = image;
        flipped[0x300] ^= 0x01;
        assert!(identify_ipl(&flipped).is_none());
    }
}
