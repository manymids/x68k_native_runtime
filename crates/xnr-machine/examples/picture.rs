//! Replay writes to the video devices and save the pictures that they make.
//! `tools/oracle/screen.py` sends the same writes to the oracle.
//!
//!     picture WRITES OUT_DIR
//!
//! WRITES is a row of records: address and length, 32 bits each and the high
//! byte first, then the bytes. The address `$FFFFFFFF` lets two frames pass and
//! saves `N.565`: width and height, 16 bits each, and the dots.

use std::{env, fs, process::ExitCode, time::Instant};

use xnr_machine::RamBus;
use xnr_types::GuestAddr;

fn main() -> ExitCode {
    let args: Vec<_> = env::args().skip(1).collect();
    let [writes, out] = &args[..] else {
        eprintln!("usage: picture WRITES OUT_DIR");
        return ExitCode::from(2);
    };
    let writes = fs::read(writes).expect("the writes can be read");
    let mut bus = RamBus::xvi();
    bus.show_screen();
    let mut rest = &writes[..];
    let (mut shots, mut spent) = (0u32, 0.0);
    while let Some((head, tail)) = rest.split_first_chunk::<8>() {
        let address = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
        let length = u32::from_be_bytes([head[4], head[5], head[6], head[7]]) as usize;
        let (bytes, tail) = tail.split_at(length);
        rest = tail;
        if address != u32::MAX {
            // The sprite controller takes a lone byte into both halves of a word.
            let (words, last) = match address & 1 {
                0 => bytes.as_chunks::<2>(),
                _ => (&[][..], bytes),
            };
            let words = (address..).step_by(2).zip(words);
            for (at, word) in words {
                bus.write_word(GuestAddr(at), u16::from_be_bytes(*word))
                    .unwrap_or_else(|_| panic!("a write to ${at:X}"));
            }
            for (at, byte) in (address + (length - last.len()) as u32..).zip(last) {
                bus.write_byte(GuestAddr(at), *byte)
                    .unwrap_or_else(|_| panic!("a write to ${at:X}"));
            }
            continue;
        }
        let (until, began) = (bus.frames() + 2, Instant::now());
        while bus.frames() < until {
            bus.advance_mfp(100);
        }
        spent += began.elapsed().as_secs_f64();
        let picture = bus.picture().expect("the screen is on");
        let mut saved = Vec::new();
        for size in [picture.width, picture.height] {
            saved.extend((size as u16).to_be_bytes());
        }
        saved.extend(picture.pixels.iter().flat_map(|dot| dot.to_be_bytes()));
        fs::write(format!("{out}/{shots}.565"), saved).expect("the picture can be written");
        shots += 1;
    }
    println!(
        "{shots} pictures, {:.3} ms a frame",
        spent * 500.0 / f64::from(shots.max(1))
    );
    ExitCode::SUCCESS
}
