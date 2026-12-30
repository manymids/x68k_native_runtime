//! Compare two guest observations. Bytes are compared as stored.
//! A side with no cell capture is reported. It is not treated as a pixel match.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Observation {
    pub stdout: Vec<u8>,
    pub exit_code: i32,
    /// Glyph cells in emission order. Each graphic byte contributes 16 bytes
    /// from plane 0, then plane 1, then plane 2. `None` means this side did
    /// not capture cells.
    pub cells: Option<Vec<u8>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cells {
    Equal,
    Differ,
    /// One side did not capture cells. The reason is part of the result.
    Uncaptured {
        reason: &'static str,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub stdout_equal: bool,
    pub exit_equal: bool,
    pub cells: Cells,
}

impl Diff {
    /// Console bytes, the exit code, and captured cells all agree.
    /// A missing cell capture does not pass this check.
    pub fn same(&self) -> bool {
        self.stdout_equal && self.exit_equal && self.cells == Cells::Equal
    }
}

pub fn compare(left: &Observation, right: &Observation) -> Diff {
    let cells = match (&left.cells, &right.cells) {
        (Some(a), Some(b)) if a == b => Cells::Equal,
        (Some(_), Some(_)) => Cells::Differ,
        (None, None) => Cells::Uncaptured {
            reason: "neither side captured text cells",
        },
        (None, Some(_)) => Cells::Uncaptured {
            reason: "the left side has no text cells",
        },
        (Some(_), None) => Cells::Uncaptured {
            reason: "the right side has no text cells",
        },
    };
    Diff {
        stdout_equal: left.stdout == right.stdout,
        exit_equal: left.exit_code == right.exit_code,
        cells,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obs(stdout: &[u8], exit_code: i32, cells: Option<&[u8]>) -> Observation {
        Observation {
            stdout: stdout.to_vec(),
            exit_code,
            cells: cells.map(|bytes| bytes.to_vec()),
        }
    }

    #[test]
    fn equal_cells_are_the_same_observation() {
        let side = obs(b"hello\r\n", 0, Some(&[1, 2, 3]));
        assert!(compare(&side, &side).same());
    }

    #[test]
    fn a_different_cell_is_not_a_match() {
        let left = obs(b"hello\r\n", 0, Some(&[1]));
        let right = obs(b"hello\r\n", 0, Some(&[2]));
        let found = compare(&left, &right);
        assert!(found.stdout_equal);
        assert!(found.exit_equal);
        assert_eq!(found.cells, Cells::Differ);
        assert!(!found.same());
    }

    #[test]
    fn a_missing_capture_is_not_a_pixel_match() {
        let left = obs(b"hello\r\n", 0, None);
        let right = obs(b"hello\r\n", 0, Some(&[1]));
        let found = compare(&left, &right);
        assert!(!found.same());
        assert_eq!(
            found.cells,
            Cells::Uncaptured {
                reason: "the left side has no text cells",
            }
        );
    }
}
