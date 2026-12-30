//! `--memory` from outside: how much the guest has, and what it finds.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

mod guest;
use guest::size_of_memory;

struct Place(PathBuf);

impl Place {
    fn new(name: &str) -> Self {
        let folder = std::env::temp_dir().join(format!("xnr-memory-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        // OVER.X looks at the byte after the last.
        for (name, over) in [("SIZE.X", &[][..]), ("OVER.X", &[0x4A11])] {
            fs::write(folder.join(name), size_of_memory(over).file()).unwrap();
        }
        Self(folder)
    }

    fn xnr(&self, line: &str) -> Output {
        let xnr = std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into());
        Command::new(xnr)
            .args(line.split(' '))
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn has(output: &Output, words: &str) -> bool {
    let all = [&output.stdout[..], &output.stderr].concat();
    String::from_utf8_lossy(&all)
        .replace(' ', "")
        .contains(&words.replace(' ', ""))
}

#[test]
fn a_guest_has_the_memory_that_is_asked_for() {
    let place = Place::new("size");
    for command in ["run --mode app-only --drive .", "run SIZE.X"] {
        let program = if command.ends_with('.') {
            " SIZE.X"
        } else {
            ""
        };
        for (option, size) in [("", 2), (" --memory 1", 1), (" --memory 12", 12)] {
            let line = format!("{command}{option}{program}");
            let out = place.xnr(&line);
            assert!(
                has(&out, &format!("\"guest_exit_code\": {size}")),
                "{line}: {out:?}"
            );
        }
    }
}

#[test]
fn nothing_is_after_the_end_of_memory() {
    let place = Place::new("over");
    // After 12 MB there is graphic VRAM.
    for size in [1, 2, 7, 11] {
        let out = place.xnr(&format!(
            "run --mode app-only --drive . --memory {size} OVER.X"
        ));
        assert!(has(&out, "guest_fault"), "{size}: {out:?}");
    }
}

#[test]
fn no_other_size_is_taken() {
    let place = Place::new("wrong");
    for size in ["0", "13", "-1", "2.5", "2MB", "4294967298"] {
        for line in [
            format!("run --mode app-only --memory {size} --drive . SIZE.X"),
            format!("run SIZE.X --memory {size}"),
            format!("play --memory {size} --drive . SIZE.X"),
        ] {
            let out = place.xnr(&line);
            assert_eq!(out.status.code(), Some(2), "{line}");
            assert!(has(&out, "from 1 to 12"), "{line}: {out:?}");
        }
    }
}
