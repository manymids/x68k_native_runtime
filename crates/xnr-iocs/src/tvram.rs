//! 8×16 text into the 1024×1024, 4-plane TVRAM bitmap.
//!
//! A pixel's guest byte is `y * 128 + (x >> 3)` inside a plane, and the high
//! bit is the left pixel. M0 draws the plain CGROM glyph into planes 0 and 1
//! (`reports/p1-tvram.md`). Planes 2 and 3 stay clear.

use xnr_machine::TVRAM_PLANE;

/// Columns of the console a program starts with.
const COLUMNS: u16 = 96;

/// Its last row.
const LAST_ROW: u16 = 30;

/// Sixteen rows of one text cell on `plane` (`0`, `$20000`, `$40000`, `$60000`).
pub fn read_ank(tvram: &[u8], col: u16, row: u16, plane: u32) -> [u8; 16] {
    let x = (u32::from(col) * 8) & 0x3FF;
    let y0 = (u32::from(row) * 16) & 0x3FF;
    let mut out = [0u8; 16];
    for line in 0..16u32 {
        let y = (y0 + line) & 0x3FF;
        let addr = (y * 128 + (x >> 3)) as usize + plane as usize;
        out[line as usize] = tvram[addr];
    }
    out
}

/// Cells written by replaying `stdout` from column 0, row 0.
///
/// Graphic bytes (anything other than CR or LF) contribute plane 0, plane 1,
/// then plane 2, 16 bytes each. This follows plain text that stays on the
/// screen; it does not know control sequences or scrolling.
pub fn cells_from_stdout(tvram: &[u8], stdout: &[u8]) -> Vec<u8> {
    let mut col = 0u16;
    let mut row = 0u16;
    let mut out = Vec::new();
    for byte in stdout {
        if col >= COLUMNS {
            col = 0;
            row = (row + 1).min(LAST_ROW);
        }
        match *byte {
            0x0D => col = 0,
            0x0A => row = (row + 1).min(LAST_ROW),
            _ => {
                for plane in [0, TVRAM_PLANE, TVRAM_PLANE * 2] {
                    out.extend(read_ank(tvram, col, row, plane));
                }
                col += 1;
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_of_96_characters_wraps_at_the_next_one() {
        let mut tvram = vec![0u8; 0x8_0000];
        // First line of column 95 on row 0, and of column 0 on rows 1 and 2.
        tvram[95] = 1;
        tvram[16 * 128] = 2;
        tvram[32 * 128] = 3;
        let mut text = vec![b'x'; 97];
        text.extend_from_slice(b"\r\ny");
        let cells = cells_from_stdout(&tvram, &text);
        assert_eq!(cells.len(), 98 * 48);
        assert_eq!([cells[95 * 48], cells[96 * 48], cells[97 * 48]], [1, 2, 3]);
    }
}
