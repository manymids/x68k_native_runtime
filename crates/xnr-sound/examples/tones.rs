//! `tones FILE OUT`: play events from a file, for tools/oracle/sound.py. A line
//! is the cycle and then `fm REGISTER VALUE`, `samples BYTE`, `play 0|1`,
//! `rate N`, `silent SIDES` or `end NAME`. `end` saves what was heard since the
//! last one as OUT/NAME, 16 bits, left and right, and begins with new chips.

use std::path::Path;

use xnr_machine::{SoundChange, SoundEvent};
use xnr_sound::Synth;

fn main() {
    let mut args = std::env::args().skip(1);
    let (file, out) = (args.next().unwrap(), args.next().unwrap());
    let mut events = Vec::new();
    for line in std::fs::read_to_string(file).unwrap().lines() {
        let words: Vec<_> = line.split_whitespace().collect();
        let at = words[0].parse().unwrap();
        let number = |place: usize| words[place].parse::<u32>().unwrap();
        let change = match words[1] {
            "fm" => SoundChange::Fm(number(2) as u8, number(3) as u8),
            "samples" => SoundChange::Samples(number(2) as u8),
            "play" => SoundChange::Playing(number(2) != 0),
            "rate" => SoundChange::Rate(number(2)),
            "silent" => SoundChange::Silent(number(2) as u8),
            _ => {
                let mut heard = Vec::new();
                Synth::new(0).play(&events, at, &mut heard);
                let bytes: Vec<u8> = heard
                    .iter()
                    .flatten()
                    .flat_map(|v| v.to_le_bytes())
                    .collect();
                std::fs::write(Path::new(&out).join(words[2]), bytes).unwrap();
                events.clear();
                continue;
            }
        };
        events.push(SoundEvent { at, change });
    }
}
