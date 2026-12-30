//! `xnr play` from outside, as an app starts it.

use std::fs;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

mod guest;

const TOOL: &[u8] = include_bytes!("../../../tests/guest/service/tool.x");

struct Player {
    folder: PathBuf,
    child: Child,
}

impl Player {
    fn new(name: &str, options: &[&str], arguments: &[&str]) -> Self {
        Self::with(TOOL, name, options, arguments)
    }

    fn with(program: &[u8], name: &str, options: &[&str], arguments: &[&str]) -> Self {
        let folder = std::env::temp_dir().join(format!("xnr-play-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("TOOL.X"), program).unwrap();
        let xnr = std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into());
        let child = Command::new(xnr)
            .arg("play")
            .args(options)
            .arg("--drive")
            .arg(&folder)
            .arg("TOOL.X")
            .args(arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        Self { folder, child }
    }

    /// The kind of the next message, its two sides, its frame and what it holds.
    fn message(&mut self) -> (Vec<u8>, [u16; 2], u32, Vec<u8>) {
        let out = self.child.stdout.as_mut().unwrap();
        let mut head = [0; 16];
        out.read_exact(&mut head).unwrap();
        let long = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap());
        let mut body = vec![0; long(12) as usize];
        out.read_exact(&mut body).unwrap();
        let sides = [long(4) as u16, (long(4) >> 16) as u16];
        (head[..4].to_vec(), sides, long(8), body)
    }

    /// Reads to the last message, and gives the pictures before it, what it
    /// says and the exit code.
    fn end(&mut self) -> (usize, String, Option<i32>) {
        for pictures in 0.. {
            let (kind, sides, _, body) = self.message();
            if kind == b"XNRE" {
                let code = self.child.wait().unwrap().code();
                return (pictures, String::from_utf8(body).unwrap(), code);
            }
            assert_eq!(kind, b"XNRP");
            assert_eq!(
                body.len(),
                usize::from(sides[0]) * usize::from(sides[1]) * 2
            );
        }
        unreachable!()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

#[test]
fn a_program_that_ends_says_so_after_its_last_picture() {
    let mut player = Player::new("ends", &["--fast"], &["e", "WORD"]);
    let (pictures, said, code) = player.end();
    assert!(pictures > 0);
    assert!(
        said.starts_with("the program ended with exit code"),
        "{said}"
    );
    assert_eq!(code, Some(0));
}

/// As much as there can be, unless it is said.
#[test]
fn a_game_has_twelve_megabytes_or_what_is_asked_for() {
    let size = guest::size_of_memory(&[]).file();
    for (name, option, wanted) in [
        ("most", &[][..], 12),
        ("two", &["--memory", "2"], 2),
        // As the window and the app give it, before the options of a game.
        ("first", &["--memory", "3", "--path", "A:\\"], 3),
    ] {
        let options = [&["--fast"], option].concat();
        let (_, said, _) = Player::with(&size, name, &options, &[]).end();
        assert_eq!(said, format!("the program ended with exit code {wanted}"));
    }
}

#[test]
fn it_goes_on_until_the_host_says_quit_or_goes_away() {
    for (name, last) in [("quit", &b"pause\nnonsense\nquit\n"[..]), ("gone", b"")] {
        // It waits for a key that nobody presses.
        let mut player = Player::new(name, &[], &["k"]);
        let (kind, sides, _, _) = player.message();
        assert_eq!((&kind[..], sides), (&b"XNRP"[..], [768, 512]));
        let mut input = player.child.stdin.take().unwrap();
        input.write_all(last).unwrap();
        drop(input);
        let (_, said, code) = player.end();
        assert_eq!((said.as_str(), code), ("told to stop", Some(0)));
    }
}

/// Pictures may come before what is said, and one comes after `loaded`, though
/// it is the same as before.
#[test]
fn a_state_is_written_and_taken_by_this_program_and_the_next() {
    fn said(player: &mut Player) -> String {
        loop {
            let (kind, _, _, body) = player.message();
            match &kind[..] {
                b"XNRT" => return String::from_utf8(body).unwrap(),
                b"XNRE" => panic!("{}", String::from_utf8_lossy(&body)),
                _ => {}
            }
        }
    }
    let file = std::env::temp_dir().join(format!("xnr-play-{} 状態.xst", std::process::id()));
    let mut player = Player::new("saves", &["--sound"], &["k"]);
    let mut input = player.child.stdin.take().unwrap();
    let path = file.display();
    writeln!(input, "load {path}").unwrap();
    assert!(said(&mut player).starts_with("not loaded: host: "));
    writeln!(input, "save {path}").unwrap();
    assert_eq!(said(&mut player), "saved");
    writeln!(input, "load {path}").unwrap();
    assert_eq!(said(&mut player), "loaded");
    writeln!(
        input,
        "save {path}{0}nowhere{0}x",
        std::path::MAIN_SEPARATOR
    )
    .unwrap();
    assert!(said(&mut player).starts_with("not saved: host: "));
    writeln!(input, "quit").unwrap();
    while player.message().0 != b"XNRE" {}
    let option = file.to_str().unwrap();
    let mut next = Player::new("goes-on", &["--state", option], &["k"]);
    assert_eq!(said(&mut next), "loaded");
    assert_eq!(next.message().0, b"XNRP");
    // Another program does not take it, and starts.
    let mut other = Player::new("other", &["--fast", "--state", option], &["e", "WORD"]);
    assert!(said(&mut other).starts_with("not loaded: other: "));
    let (_, end, _) = other.end();
    assert!(end.starts_with("the program ended"), "{end}");
    fs::remove_file(file).unwrap();
}

#[test]
fn it_ends_when_nobody_reads_though_the_picture_stands_still() {
    // moveq #$AF,d0 ; trap #15 ; bra.s *: it puts the cursor out, which would
    // blink, and turns round for ever.
    let code = [0x70, 0xAF, 0x4E, 0x4F, 0x60, 0xFE];
    let mut still = vec![0; 64];
    still[..2].copy_from_slice(b"HU");
    still[15] = code.len() as u8;
    still.extend(code);
    let mut player = Player::with(&still, "unread", &["--sound", "--fast"], &[]);
    // Two seconds of sound: a cursor would have blinked in the last one.
    let (mut samples, mut last) = (0, 0);
    while samples < 125_000 {
        match player.message() {
            (kind, _, _, body) if kind == b"XNRS" => samples += body.len() / 4,
            _ => last = samples,
        }
    }
    assert!(last < 62_500, "the picture does not stand still");
    // Only the output is closed. The input stays open.
    drop(player.child.stdout.take());
    for _ in 0..600 {
        if let Some(status) = player.child.try_wait().unwrap() {
            assert_eq!(status.code(), Some(0));
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("it goes on");
}

#[test]
fn sound_comes_when_it_is_asked_for() {
    let mut player = Player::new("sound", &["--sound", "--fast"], &["e", "WORD"]);
    let mut samples = 0;
    loop {
        let (kind, sides, _, body) = player.message();
        match &kind[..] {
            b"XNRS" => {
                assert_eq!(sides, [62_500, 0]);
                assert_eq!(body.len() % 4, 0);
                samples += body.len() / 4;
            }
            b"XNRE" => break,
            _ => {}
        }
    }
    assert!(samples > 0);
}

/// The messages of MIDI in the next `XNRM`.
fn midi(player: &mut Player) -> Vec<Vec<u8>> {
    let body = loop {
        let (kind, _, _, body) = player.message();
        match &kind[..] {
            b"XNRM" => break body,
            b"XNRP" | b"XNRT" => {}
            other => panic!("{other:?}"),
        }
    };
    let (mut at, mut messages) = (0, Vec::new());
    while at < body.len() {
        let length = usize::from(u16::from_le_bytes([body[at + 4], body[at + 5]]));
        messages.push(body[at + 6..at + 6 + length].to_vec());
        at += 6 + length;
    }
    messages
}

#[test]
fn an_instrument_hears_midi_and_again_what_it_needs_after_a_load() {
    let send = |byte| [0x13FC, byte, 0x00EA, 0xFA0D];
    let program = guest::Code::default()
        // _SUPER, and register 1 for the group of the sender, which is off after
        // a reset: bit 0 of register 55 lets it send.
        .put(&[0x42A7, 0xFF20, 0x13FC, 5, 0x00EA, 0xFA03])
        .put(&[0x13FC, 1, 0x00EA, 0xFA0B])
        .put(&[send(0xC3), send(5), send(0x93), send(60), send(100)].concat())
        .put(&[0x60FE])
        .file();
    let mut player = Player::with(&program, "midi", &["--midi"], &[]);
    let mut heard = Vec::new();
    while heard.len() < 2 {
        heard.extend(midi(&mut player));
    }
    assert_eq!(heard, [vec![0xC3, 5], vec![0x93, 60, 100]]);
    let state = player.folder.with_extension("xst");
    let orders = format!("save {0}\nload {0}\n", state.display());
    let input = player.child.stdin.as_mut().unwrap();
    input.write_all(orders.as_bytes()).unwrap();
    input.flush().unwrap();
    heard.clear();
    while heard.len() < 49 {
        heard.extend(midi(&mut player));
    }
    fs::remove_file(state).unwrap();
    // All is silent, and the notes do not begin again.
    assert_eq!(heard[..2], [[0xB0, 120, 0], [0xB0, 123, 0]]);
    assert_eq!(heard[48..], [[0xC3, 5]]);
}

#[test]
fn a_program_that_is_not_there_is_an_error() {
    let folder = std::env::temp_dir().join(format!("xnr-play-none-{}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let xnr = std::env::var_os("XNR_EXE").unwrap_or_else(|| env!("CARGO_BIN_EXE_xnr").into());
    let run = Command::new(xnr)
        .args(["play", "--drive"])
        .arg(&folder)
        .arg("NONE.X")
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    fs::remove_dir_all(&folder).unwrap();
    assert_eq!(run.status.code(), Some(1));
    assert_eq!(run.stdout[..4], *b"XNRE");
    assert!(String::from_utf8_lossy(&run.stdout).ends_with("no such file (-2)"));
}

/// `extb.l`, which the 68000 does not have, gives the exit code.
fn extb_x() -> Vec<u8> {
    // moveq #0,d0 ; move.b #$85,d0 ; extb.l d0 ; neg.l d0 ; move.w d0,-(sp) ; _EXIT2
    guest::Code::default()
        .put(&[0x7000, 0x103C, 0x0085, 0x49C0, 0x4480, 0x3F00, 0xFF4C])
        .file()
}

#[test]
fn a_program_for_the_68030_runs_on_one() {
    for cpu in ["68030", "68040", "68ec030"] {
        let mut player = Player::with(
            &extb_x(),
            &format!("extb-{cpu}"),
            &["--fast", "--cpu", cpu],
            &[],
        );
        let (_, end, code) = player.end();
        assert!(
            end.starts_with("the program ended with exit code 123"),
            "{cpu}: {end}"
        );
        assert_eq!(code, Some(0), "{cpu}");
    }
    let mut player = Player::with(&extb_x(), "extb-68000", &["--fast"], &[]);
    let (_, end, _) = player.end();
    assert!(
        !end.starts_with("the program ended with exit code 123"),
        "{end}"
    );
}

#[test]
fn a_sprite_of_sylvia_is_on_the_picture() {
    let program = guest::Code::default()
        // _SUPER ; lea $EB7000,a0 ; move.b #0,2(a0)
        .put(&[0x42A7, 0xFF20, 0x41F9, 0x00EB, 0x7000, 0x117C, 0, 2])
        // lea (red,pc),a1 ; move.l a1,d0 ; lsl.l #8,d0 ; move.l d0,$18(a0): the
        // address is the three bytes from $18 on.
        .to(0x43FA, "red")
        .put(&[0x2009, 0xE188, 0x2140, 0x0018])
        // 2 by 2 dots at 10, 20, shown and not seen through
        .put(&[
            0x317C, 2, 0x1C, 0x317C, 2, 0x1E, 0x317C, 10, 4, 0x317C, 20, 6,
        ])
        .put(&[0x117C, 4, 0x12, 0x117C, 0xFF, 0x14])
        // CREATE, UPDATE, DRAW and PRESENT, then round for ever
        .put(&[0x117C, 0x4D, 0, 0x60FE])
        .at("red")
        .put(&[0xF800; 4])
        .file();
    for (name, options, there) in [
        (
            "sylvia-68030",
            &["--cpu", "68030", "--ext", "sylvia"][..],
            true,
        ),
        ("sylvia-68000", &["--ext", "sylvia"][..], true),
        ("sylvia-none", &["--cpu", "68030"][..], false),
    ] {
        let mut player = Player::with(&program, name, options, &[]);
        let mut seen = None;
        for _ in 0..30 {
            let (kind, sides, _, body) = player.message();
            if kind == b"XNRP" {
                let width = usize::from(sides[0]);
                let at = (20 * width + 10) * 2;
                seen = Some(u16::from_le_bytes([body[at], body[at + 1]]));
                if seen == Some(0xF800) {
                    break;
                }
            }
        }
        assert_eq!(seen == Some(0xF800), there, "{name}: {seen:x?}");
    }
}
