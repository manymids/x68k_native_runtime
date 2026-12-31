//! Makes the sound of the X68000 from what was done to its sound chips.
//!
//! The YM2151 is that of `ymfm-opm`. The MSM6258, the filter behind it and how
//! loud the two are comes from data sheets and the circuit diagram of the X68000
//! XVI. What comes from where is in `docs/device-sources.md`.

mod adpcm;
mod ymf288;

use std::collections::VecDeque;
use std::fmt;

use xnr_machine::{SoundChange, SoundEvent};
use ymfm_opm::{Ym2151, YmfmOutput2};

use crate::adpcm::Voice;
use crate::ymf288::Ymf288;

/// Samples in a second: the 4 MHz of the YM2151, divided by 64.
pub const RATE: u32 = 62_500;

/// Cycles of 10 MHz in a sample.
const CYCLES: u64 = 160;

/// Samples made at once, at most.
const BLOCK: usize = 128;

/// The register that holds and lets go the keys, and its bits for the channel.
const KEYS: u8 = 0x08;
const CHANNEL: u8 = 0x07;

/// Both chips together, so that the MSM6258 at its loudest has room.
const FM_GAIN: f32 = 0.5;

/// A step of 12 bits of the MSM6258, in steps of 16 bits of the YM2151. Its
/// converter goes twice as far as the YM3012, 16 bits are 16 times as fine, and
/// they are mixed through 1.5 + 2.2 and 3.9 kOhm.
const ADPCM_GAIN: f32 = FM_GAIN * 32.0 * 3.9 / (1.5 + 2.2);

/// How loud the YMF288 and the PCM of the Mercury Unit are, beside the YM2151.
/// Their ratios are those of `goose_sharp_x68000`.
const OPN_GAIN: f32 = FM_GAIN;
const PCM_GAIN: f32 = 0.75;

/// Samples of the YMF288 and of this crate in the same time: 500000 / 9 and
/// 62500 in a second.
const OPN_SAMPLES: u32 = 8;
const OWN_SAMPLES: u32 = 9;

/// The YMF288 and where it is between two of its samples.
#[derive(Clone)]
struct Opn {
    chip: Ymf288,
    at: u32,
    last: [i32; 2],
    next: [i32; 2],
}

impl Opn {
    fn new() -> Self {
        Self {
            chip: Ymf288::new(),
            at: 0,
            last: [0; 2],
            next: [0; 2],
        }
    }

    fn sample(&mut self) -> [f32; 2] {
        self.at += OPN_SAMPLES;
        while self.at >= OWN_SAMPLES {
            self.at -= OWN_SAMPLES;
            self.last = self.next;
            self.next = self.chip.sample();
        }
        let part = self.at as f32 / OWN_SAMPLES as f32;
        [0, 1].map(|side| {
            let step = (self.next[side] - self.last[side]) as f32;
            self.last[side] as f32 + step * part
        })
    }
}

/// Makes the sound.
#[derive(Clone)]
pub struct Synth {
    /// Samples made since the machine began. Each begins at a multiple of
    /// [`CYCLES`].
    made: u64,
    fm: Ym2151,
    /// Writes that wait for a sample to pass, see [`Self::write`].
    writes: VecDeque<(u8, u8)>,
    /// The channels whose keys were written since the last sample, by bit.
    keys: u8,
    adpcm: Voice,
    /// How loud the MSM6258 is on the left and on the right.
    sides: [f32; 2],
    /// Nothing until the YMF288 is written to.
    opn: Option<Box<Opn>>,
    /// The frame of the PCM of the Mercury Unit that is held.
    pcm: [i16; 2],
}

impl fmt::Debug for Synth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Synth")
            .field("made", &self.made)
            .field("writes", &self.writes)
            .field("adpcm", &self.adpcm)
            .field("sides", &self.sides)
            .finish_non_exhaustive()
    }
}

impl Synth {
    /// Chips as after a reset. Their sound begins at `now`.
    pub fn new(now: u64) -> Self {
        let mut fm = Ym2151::new();
        fm.reset();
        Self {
            made: now / CYCLES,
            fm,
            writes: VecDeque::new(),
            keys: 0,
            adpcm: Voice::new(),
            sides: [ADPCM_GAIN; 2],
            opn: None,
            pcm: [0; 2],
        }
    }

    /// Append the samples that begin before `until`, left and right, with `events`
    /// in them. These are in the order of time.
    pub fn play(&mut self, events: &[SoundEvent], until: u64, out: &mut Vec<[i16; 2]>) {
        for event in events {
            self.make(event.at.min(until), out);
            self.change(event.change);
        }
        self.make(until, out);
    }

    fn change(&mut self, change: SoundChange) {
        match change {
            SoundChange::Fm(register, value) => {
                self.writes.push_back((register, value));
                self.write();
            }
            SoundChange::TimerA => self.fm.timer_expired(0),
            SoundChange::Samples(byte) => self.adpcm.take(byte),
            SoundChange::Playing(playing) => self.adpcm.play(playing),
            SoundChange::Rate(rate) => self.adpcm.set_rate(rate),
            SoundChange::Silent(sides) => {
                // Bit 1 is the left and bit 0 the right.
                self.sides = [2, 1].map(|bit| if sides & bit == 0 { ADPCM_GAIN } else { 0.0 });
            }
            SoundChange::Midi(_) => {}
            SoundChange::Opn(register, value) => {
                let opn = self.opn.get_or_insert_with(|| Box::new(Opn::new()));
                opn.chip.write(register, value);
            }
            SoundChange::OpnTimerA => {
                if let Some(opn) = &mut self.opn {
                    opn.chip.timer_a();
                }
            }
            SoundChange::Pcm(left, right) => self.pcm = [left, right],
        }
    }

    /// Write what waits. The YM2151 needs 68 clocks for a write and 64 for a
    /// sample, so it always has a sample between two writes and sees that a key
    /// was let go before it is held again. Here many writes have the same time.
    fn write(&mut self) {
        while let Some(&(register, value)) = self.writes.front() {
            if register == KEYS {
                let channel = 1 << (value & CHANNEL);
                if self.keys & channel != 0 {
                    return;
                }
                self.keys |= channel;
            }
            self.fm.write_address(register);
            self.fm.write_data(value);
            self.writes.pop_front();
        }
    }

    fn make(&mut self, until: u64, out: &mut Vec<[i16; 2]>) {
        let mut left = until.div_ceil(CYCLES).saturating_sub(self.made);
        self.made += left;
        while left > 0 {
            let most = if self.writes.is_empty() { BLOCK } else { 1 };
            let count = most.min(usize::try_from(left).unwrap_or(BLOCK));
            left -= count as u64;
            let mut block = [YmfmOutput2 { data: [0; 2] }; BLOCK];
            let block = &mut block[..count];
            self.fm.generate(block);
            self.keys = 0;
            self.write();
            out.extend(block.iter().map(|fm| {
                let adpcm = if self.adpcm.is_asleep() {
                    0.0
                } else {
                    self.adpcm.next()
                };
                let opn = self.opn.as_mut().map_or([0.0; 2], |opn| opn.sample());
                // `as` stops at the ends of 16 bits.
                [0, 1].map(|side| {
                    let mercury = opn[side] * OPN_GAIN + f32::from(self.pcm[side]) * PCM_GAIN;
                    (fm.data[side] as f32 * FM_GAIN + adpcm * self.sides[side] + mercury).round()
                        as i16
                })
            }));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use xnr_machine::RamBus;
    use xnr_types::{AddressMask, GuestAddr};

    use super::*;
    use crate::adpcm::{encode, gain};

    const SECOND: u64 = 10_000_000;

    fn at(at: u64, changes: impl IntoIterator<Item = SoundChange>) -> Vec<SoundEvent> {
        let event = |change| SoundEvent { at, change };
        changes.into_iter().map(event).collect()
    }

    fn fm(writes: &[(u8, u8)]) -> impl Iterator<Item = SoundChange> + '_ {
        writes.iter().map(|&(r, v)| SoundChange::Fm(r, v))
    }

    fn play(events: &[SoundEvent], until: u64) -> Vec<[i16; 2]> {
        let mut out = Vec::new();
        Synth::new(0).play(events, until, &mut out);
        out
    }

    fn loudest(heard: &[[i16; 2]], side: usize) -> i32 {
        let sizes = heard.iter().map(|both| i32::from(both[side]).abs());
        sizes.max().unwrap_or(0)
    }

    /// Waves in a second, from the first to the last time it goes up through 0.
    fn frequency(heard: &[[i16; 2]]) -> f64 {
        let mut ups = Vec::new();
        for (i, pair) in heard.windows(2).enumerate() {
            let (a, b) = (f64::from(pair[0][0]), f64::from(pair[1][0]));
            if a < 0.0 && b >= 0.0 {
                ups.push(i as f64 + a / (a - b));
            }
        }
        (ups.len() - 1) as f64 * f64::from(RATE) / (ups[ups.len() - 1] - ups[0])
    }

    /// How much of `frequency` is in it, as the height of a wave.
    fn height(heard: &[[i16; 2]], frequency: f64) -> f64 {
        let (mut sine, mut cosine) = (0.0, 0.0);
        for (i, both) in heard.iter().enumerate() {
            let turn = TAU * frequency * i as f64 / f64::from(RATE);
            sine += f64::from(both[0]) * turn.sin();
            cosine += f64::from(both[0]) * turn.cos();
        }
        2.0 * sine.hypot(cosine) / heard.len() as f64
    }

    /// A sine on channel 0: four slots that are heard, and only one of them loud.
    const TONE: [(u8, u8); 12] = [
        (0x20, 0xC7),
        (0x28, 0x4A),
        (0x30, 0x00),
        (0x40, 0x01),
        (0x60, 0x00),
        (0x68, 0x7F),
        (0x70, 0x7F),
        (0x78, 0x7F),
        (0x80, 0x1F),
        (0xA0, 0x00),
        (0xC0, 0x00),
        (0xE0, 0x0F),
    ];
    const HOLD: (u8, u8) = (0x08, 0x08);
    const LET_GO: (u8, u8) = (0x08, 0x00);

    /// The MSM6258 with a sine of `frequency`, as the machine tells of it: a byte
    /// every two samples, at the end of a line of 317 cycles.
    fn tone(frequency: f64, size: f64, samples: u32) -> Vec<SoundEvent> {
        let wave =
            (0..samples).map(|i| (size * (TAU * frequency * f64::from(i) / 15_625.0).sin()) as i32);
        let mut events = at(0, [SoundChange::Rate(15_625), SoundChange::Playing(true)]);
        for (i, byte) in (0..).zip(encode(&wave.collect::<Vec<_>>())) {
            let time: u64 = (640 + i * 1_280_u64).next_multiple_of(317);
            events.extend(at(time, [SoundChange::Samples(byte)]));
        }
        events
    }

    #[test]
    fn there_are_as_many_samples_as_time() {
        assert_eq!(play(&[], SECOND).len(), RATE as usize);
        // They begin at 960, 1,120 and so on.
        let mut synth = Synth::new(1_000);
        let mut out = Vec::new();
        synth.play(&[], 0, &mut out);
        synth.play(&[], 960, &mut out);
        assert_eq!(out.len(), 0);
        synth.play(&[], 961, &mut out);
        synth.play(&[], 1_120, &mut out);
        assert_eq!(out.len(), 1);
        for until in (1_160..=101_000).step_by(37) {
            synth.play(&[], until, &mut out);
        }
        synth.play(&[], 101_000, &mut out);
        assert_eq!(out.len(), 626);
        assert!(out.iter().all(|both| *both == [0, 0]));
    }

    #[test]
    fn a_note_of_the_fm_chip_has_its_pitch() {
        let events = at(0, fm(&TONE).chain(fm(&[HOLD])));
        let heard = play(&events, SECOND);
        // The manual gives 440 Hz for key code 4A at 3.579545 MHz.
        let expected = 440.0 * 4.0 / 3.579_545;
        let measured = frequency(&heard[1_000..]);
        println!("{measured:.2} Hz for {expected:.2}, {}", loudest(&heard, 0));
        assert!((measured / expected - 1.0).abs() < 0.002, "{measured}");
    }

    #[test]
    fn the_fm_chip_has_its_own_sides() {
        for (sides, left, right) in [(0x47, true, false), (0x87, false, true)] {
            let events = at(0, fm(&TONE).chain(fm(&[(0x20, sides), HOLD])));
            let heard = play(&events, SECOND / 10);
            assert_eq!(loudest(&heard, 0) > 1_000, left);
            assert_eq!(loudest(&heard, 1) > 1_000, right);
        }
    }

    #[test]
    fn a_key_let_go_and_held_at_the_same_time_begins_again() {
        // A tone that dies away at once.
        let short = [(0xA0, 0x1F), (0xE0, 0xFF)];
        let mut events = at(0, fm(&TONE).chain(fm(&short)).chain(fm(&[HOLD])));
        events.extend(at(SECOND / 2, fm(&[LET_GO, HOLD])));
        let heard = play(&events, SECOND);
        let half = heard.len() / 2;
        assert!(loudest(&heard[..half], 0) > 1_000);
        assert_eq!(loudest(&heard[half - 1_000..half], 0), 0);
        assert!(loudest(&heard[half..], 0) > 1_000);
    }

    #[test]
    fn who_begins_to_listen_hears_the_note_that_is_held() {
        let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
        bus.map_opm();
        let mut write = |(register, value): (u8, u8)| {
            for (address, byte) in [(0x00E9_0001, register), (0x00E9_0003, value)] {
                bus.write_byte(GuestAddr(address), byte).unwrap();
            }
        };
        TONE.into_iter().chain([HOLD]).for_each(&mut write);
        bus.listen();
        let events = bus.take_sound();
        let heard = play(&events, SECOND / 10);
        assert!(loudest(&heard, 0) > 1_000);
        // And nothing when it is let go.
        bus.write_byte(GuestAddr(0x00E9_0001), LET_GO.0).unwrap();
        bus.write_byte(GuestAddr(0x00E9_0003), LET_GO.1).unwrap();
        bus.listen();
        let heard = play(&bus.take_sound(), SECOND / 10);
        assert_eq!(loudest(&heard, 0), 0);
    }

    #[test]
    fn timer_a_holds_the_keys_in_csm() {
        for (mode, sounds) in [(0x80, true), (0x00, false)] {
            let mut events = at(0, fm(&TONE).chain(fm(&[(0x14, mode)])));
            events.extend(at(SECOND / 100, [SoundChange::TimerA]));
            assert_eq!(loudest(&play(&events, SECOND / 10), 0) > 500, sounds);
        }
    }

    #[test]
    fn a_wave_through_the_adpcm_chip_has_its_pitch_length_and_height() {
        // Half a second.
        let events = tone(1_000.0, 1_000.0, 7_812);
        let mut events = events;
        let end = events[events.len() - 1].at + 1_280;
        events.extend(at(end, [SoundChange::Playing(false)]));
        let heard = play(&events, SECOND);
        let begins = heard.iter().position(|both| both[0].abs() > 500).unwrap();
        let ends = heard.iter().rposition(|both| both[0].abs() > 500).unwrap();
        let seconds = (ends - begins) as f64 / f64::from(RATE);
        let part = &heard[6_250..25_000];
        let (pitch, high) = (frequency(part), height(part, 1_000.0));
        let expected = 1_000.0 * f64::from(ADPCM_GAIN) * gain(1_000.0);
        println!("{pitch:.2} Hz, {seconds:.4} s, {high:.0} for {expected:.0}");
        assert!((pitch - 1_000.0).abs() < 1.0);
        assert!((seconds - 0.5).abs() < 0.002);
        assert!((high / expected - 1.0).abs() < 0.03);
    }

    #[test]
    fn port_c_silences_the_adpcm_chip_and_nothing_else() {
        for (bits, left, right) in [
            (0, true, true),
            (1, true, false),
            (2, false, true),
            (3, false, false),
        ] {
            let mut events = at(0, [SoundChange::Silent(bits)]);
            events.extend(tone(1_000.0, 1_000.0, 1_000));
            let heard = play(&events, SECOND / 20);
            assert_eq!(loudest(&heard, 0) > 5_000, left);
            assert_eq!(loudest(&heard, 1) > 5_000, right);
        }
        let events = at(
            0,
            fm(&TONE).chain(fm(&[HOLD])).chain([SoundChange::Silent(3)]),
        );
        assert!(loudest(&play(&events, SECOND / 20), 0) > 1_000);
    }

    #[test]
    fn the_sum_stops_at_the_ends_of_16_bits() {
        let loud: Vec<_> = (0..8)
            .flat_map(|channel| {
                let tone = TONE.map(|(register, value)| (register + channel, value));
                let all = [0x68, 0x70, 0x78].map(|register| (register + channel, 0));
                let rest = [0x88, 0x90, 0x98].map(|register| (register + channel, 0x1F));
                let hold = [(0x08, 0x78 | channel)];
                tone.into_iter().chain(all).chain(rest).chain(hold)
            })
            .collect();
        let mut events = at(0, fm(&loud));
        let alone = play(&events, SECOND / 10);
        println!("FM at its loudest {}", loudest(&alone, 0));
        assert!((16_000..=16_384).contains(&loudest(&alone, 0)));
        events.extend(tone(1_000.0, 2_000.0, 1_500));
        let both = play(&events, SECOND / 10);
        assert_eq!(loudest(&both, 0), 32_768);
        // It never goes round to the other end.
        assert!(both
            .windows(2)
            .all(|pair| (i32::from(pair[0][0]) - i32::from(pair[1][0])).abs() < 40_000));
    }

    #[test]
    fn nothing_is_too_much() {
        let mut events = Vec::new();
        for i in 0..=u16::MAX {
            let [register, value] = i.wrapping_mul(40_503).to_be_bytes();
            let change = match i % 7 {
                0 => SoundChange::TimerA,
                1 => SoundChange::Samples(value),
                2 => SoundChange::Playing(value & 1 != 0),
                3 => SoundChange::Rate(u32::from(i).pow(2)),
                4 => SoundChange::Silent(value),
                5 => SoundChange::Midi(value),
                _ => SoundChange::Fm(register, value),
            };
            // Some are late, and some later than the end.
            events.push(SoundEvent {
                at: u64::from(register) * 1_000,
                change,
            });
        }
        assert_eq!(play(&events, 200_000).len(), 1_250);
        let last = SoundEvent {
            at: u64::MAX,
            change: SoundChange::Rate(0),
        };
        assert_eq!(play(&[last], 1_600).len(), 10);
        let mut synth = Synth::new(u64::MAX - 1_600);
        let mut out = Vec::new();
        synth.play(&[last], u64::MAX, &mut out);
        assert_eq!(out.len(), 11);
    }

    /// `cargo test --release -p xnr-sound -- --ignored --nocapture`
    #[test]
    #[ignore = "measures"]
    fn how_long_a_second_takes() {
        let mut events = at(0, fm(&TONE).chain(fm(&[HOLD])));
        events.extend(tone(1_000.0, 1_000.0, 15_625 * 10));
        let mut synth = Synth::new(0);
        let mut out = Vec::with_capacity(RATE as usize * 11);
        let began = std::time::Instant::now();
        let mut rest = &events[..];
        for frame in 1..=600 {
            let until = frame * SECOND / 60;
            let (now, later) = rest.split_at(rest.partition_point(|event| event.at <= until));
            synth.play(now, until, &mut out);
            rest = later;
        }
        println!("{:?} for a second", began.elapsed() / 10);
    }
}

#[cfg(test)]
mod mercury_tests {
    use super::*;

    fn play(changes: &[SoundChange]) -> Vec<[i16; 2]> {
        let events: Vec<_> = changes
            .iter()
            .map(|&change| SoundEvent { at: 0, change })
            .collect();
        let mut out = Vec::new();
        Synth::new(0).play(&events, u64::from(RATE) * CYCLES / 10, &mut out);
        out
    }

    #[test]
    fn a_frame_of_pcm_is_held() {
        let out = play(&[SoundChange::Pcm(1000, -2000)]);
        assert!(out.iter().all(|&frame| frame == [750, -1500]));
    }

    #[test]
    fn the_ymf288_sounds_an_fm_tone_on_the_side_that_is_chosen() {
        // Channel 1: the last operator alone, at 617 * 55555.6 / 2^17 = 261.5 Hz, on the left.
        let mut changes = vec![
            SoundChange::Opn(0xB0, 0x07),
            SoundChange::Opn(0xB4, 0x80),
            SoundChange::Opn(0xA4, 0x22),
            SoundChange::Opn(0xA0, 0x69),
        ];
        for slot in [0x00, 0x04, 0x08, 0x0C] {
            changes.extend([
                SoundChange::Opn(0x30 + slot, 0x01),
                SoundChange::Opn(0x40 + slot, if slot == 0x0C { 0 } else { 0x7F }),
                SoundChange::Opn(0x50 + slot, 0x1F),
                SoundChange::Opn(0x80 + slot, 0x0F),
            ]);
        }
        changes.push(SoundChange::Opn(0x28, 0xF0));
        let out = play(&changes);
        assert!(out.iter().all(|frame| frame[1] == 0));
        let rises = out
            .windows(2)
            .filter(|pair| pair[0][0] < 0 && pair[1][0] >= 0)
            .count();
        // A tenth of a second.
        assert!((25..=27).contains(&rises), "{rises} waves");
    }

    #[test]
    fn the_ssg_of_the_ymf288_sounds_on_both_sides() {
        let out = play(&[
            SoundChange::Opn(0x00, 0x1C),
            SoundChange::Opn(0x01, 0x01),
            SoundChange::Opn(0x07, 0x3E),
            SoundChange::Opn(0x08, 0x0F),
        ]);
        assert!(out.iter().any(|frame| frame[0] > 500));
        assert!(out.iter().all(|frame| frame[0] == frame[1]));
    }
}
