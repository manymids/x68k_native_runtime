//! The sound of the MSM6258: from bytes to the voltage behind its filter.
//!
//! Written from the data sheet of the MSM6258, the paper of Dialogic on the
//! ADPCM of OKI and the circuit diagram of the X68000 XVI. What comes from
//! where, and what they leave open, is in `docs/device-sources.md`.

use crate::RATE;

/// Steps of the difference. Each is about 1.1 times the one before.
const STEPS: [i32; 49] = [
    16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130,
    143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658, 724, 796,
    876, 963, 1060, 1166, 1282, 1411, 1552,
];

/// How far the place in [`STEPS`] moves, by the size of the difference.
const MOVES: [isize; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Bytes that wait at most.
const DEPTH: usize = 2;

/// A change below this is not heard, in units of 12 bits.
const NOTHING: f64 = 1e-3;

/// From 4 bits to 12.
#[derive(Debug, Clone, Default)]
struct Decoder {
    value: i32,
    place: usize,
}

impl Decoder {
    fn next(&mut self, code: u8) -> i32 {
        let step = STEPS[self.place];
        let mut change = step / 8;
        for (bit, part) in [(4, step), (2, step / 2), (1, step / 4)] {
            if code & bit != 0 {
                change += part;
            }
        }
        if code & 8 != 0 {
            change = -change;
        }
        self.value = (self.value + change).clamp(-2048, 2047);
        let place = self
            .place
            .saturating_add_signed(MOVES[usize::from(code & 7)]);
        self.place = place.min(STEPS.len() - 1);
        self.value
    }
}

/// The way from the chip to where it is mixed.
#[derive(Debug, Clone)]
struct Filter {
    /// Of the low pass: what goes in, and what comes back.
    forward: [f64; 4],
    back: [f64; 4],
    kept: [f64; 3],
    /// Of the high pass.
    fall: f64,
    low: f64,
    out: f64,
}

impl Filter {
    fn new() -> Self {
        // Three resistors in a row with a capacitor behind each. The middle one
        // goes to the output of the amplifier. The first resistor has that of
        // the chip's own output before it.
        let (first, r) = (68e3 + 17e3, 68e3);
        let (c1, c2, c3) = (560e-12, 1200e-12, 180e-12);
        let one = 2.0 * r * c3 + first * (c1 + c3);
        let two = r * r * c2 * c3 + 2.0 * first * r * c1 * c3 + first * r * c2 * c3;
        let three = first * r * r * c1 * c2 * c3;
        // As a filter of samples, by the bilinear transform.
        let k = 2.0 * f64::from(RATE);
        let (one, two, three) = (one * k, two * k * k, three * k * k * k);
        let back = [
            1.0 + one + two + three,
            3.0 + one - two - 3.0 * three,
            3.0 - one - two + 3.0 * three,
            1.0 - one + two - three,
        ];
        // Two capacitors of 0.47 uF: C232 into R261 and both sides, each 1.5 and
        // 2.2 kOhm with one of its own. The faster of the two poles is taken.
        let (c, side, ground): (f64, _, _) = (0.47e-6, 3.7e3, 1.0 / 33e3);
        let (a, b) = (side * c * c, 3.0 * c + ground * side * c);
        let pole = (b + (b * b - 4.0 * a * ground).sqrt()) / (2.0 * a);
        Self {
            forward: [1.0, 3.0, 3.0, 1.0].map(|x: f64| x / back[0]),
            back: back.map(|x| x / back[0]),
            kept: [0.0; 3],
            fall: (-pole / f64::from(RATE)).exp(),
            low: 0.0,
            out: 0.0,
        }
    }

    fn next(&mut self, level: f64) -> f64 {
        let low = self.forward[0] * level + self.kept[0];
        for i in 0..3 {
            let later = self.kept.get(i + 1).copied().unwrap_or(0.0);
            self.kept[i] = self.forward[i + 1] * level - self.back[i + 1] * low + later;
        }
        self.out = self.fall * (self.out + low - self.low);
        self.low = low;
        self.out
    }

    /// Nothing more comes as long as the level stays.
    fn is_still(&self, level: f64) -> bool {
        self.out.abs() < NOTHING && (self.low - level).abs() < NOTHING
    }
}

/// The MSM6258 and what is behind it.
#[derive(Debug, Clone)]
pub(crate) struct Voice {
    playing: bool,
    decoder: Decoder,
    /// What the chip gives now, in units of 12 bits.
    level: f64,
    /// Samples of [`RATE`] in one of the chip.
    period: u32,
    /// How many of them are left. `None` until the first byte is there.
    left: Option<u32>,
    waiting: [u8; DEPTH],
    count: usize,
    byte: u8,
    /// The high half of the byte is next.
    second: bool,
    filter: Filter,
    /// The level stays, and nothing is left in the filter.
    asleep: bool,
}

impl Voice {
    pub(crate) fn new() -> Self {
        let mut voice = Self {
            playing: false,
            decoder: Decoder::default(),
            level: 0.0,
            period: 1,
            left: None,
            waiting: [0; DEPTH],
            count: 0,
            byte: 0,
            second: false,
            filter: Filter::new(),
            asleep: true,
        };
        voice.set_rate(15_625);
        voice
    }

    /// Samples in a second.
    pub(crate) fn set_rate(&mut self, rate: u32) {
        let rate = rate.clamp(1, RATE);
        self.period = (RATE + rate / 2) / rate;
        self.left = self.left.map(|left| left.min(self.period));
    }

    /// At the start the output is at its middle. At the end it stays as it is.
    pub(crate) fn play(&mut self, playing: bool) {
        self.playing = playing;
        self.left = None;
        self.count = 0;
        if playing {
            self.decoder = Decoder::default();
            self.level = 0.0;
            self.second = false;
            self.asleep = false;
        }
    }

    pub(crate) fn take(&mut self, byte: u8) {
        if !self.playing {
            return;
        }
        // One sample of time for bytes that come late.
        self.left.get_or_insert(self.period);
        self.asleep = false;
        self.count = (self.count + 1).min(DEPTH);
        self.waiting[self.count - 1] = byte;
    }

    pub(crate) fn is_asleep(&self) -> bool {
        self.asleep
    }

    /// The next sample of [`RATE`], in units of 12 bits.
    pub(crate) fn next(&mut self) -> f32 {
        if let Some(left) = &mut self.left {
            *left -= 1;
            if *left == 0 {
                *left = self.period;
                self.decode();
            }
        } else if self.filter.is_still(self.level) {
            self.asleep = true;
            return 0.0;
        }
        self.filter.next(self.level) as f32
    }

    fn decode(&mut self) {
        if !self.second && self.count > 0 {
            self.byte = self.waiting[0];
            self.waiting.rotate_left(1);
            self.count -= 1;
        }
        let code = if self.second {
            self.byte >> 4
        } else {
            self.byte & 0x0F
        };
        self.second = !self.second;
        // The converter has 10 bits.
        self.level = f64::from(self.decoder.next(code) & !3);
    }
}

/// How much is left of a tone behind the filter.
#[cfg(test)]
pub(crate) fn gain(frequency: f64) -> f64 {
    let mut filter = Filter::new();
    let mut most = 0.0_f64;
    for i in 0..RATE {
        let out =
            filter.next((std::f64::consts::TAU * frequency * f64::from(i) / f64::from(RATE)).sin());
        if i > RATE / 2 {
            most = most.max(out.abs());
        }
    }
    most
}

/// From 12 bits to 4, as in the paper: what the decoder will make is known.
#[cfg(test)]
pub(crate) fn encode(samples: &[i32]) -> Vec<u8> {
    let mut decoder = Decoder::default();
    let mut code = |&sample: &i32| {
        let mut left = sample - decoder.value;
        let mut code = if left < 0 { 8 } else { 0 };
        left = left.abs();
        let step = STEPS[decoder.place];
        for (bit, part) in [(4, step), (2, step / 2), (1, step / 4)] {
            if left >= part {
                code |= bit;
                left -= part;
            }
        }
        decoder.next(code);
        code
    };
    samples
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[first, second]| {
            let low = code(first);
            low | code(second) << 4
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    #[test]
    fn the_steps_grow_by_a_tenth() {
        for (index, step) in STEPS.into_iter().enumerate() {
            let expected = 16.0 * 1.1_f64.powi(index as i32);
            assert!((f64::from(step) - expected).abs() <= 1.0, "{index}: {step}");
        }
    }

    #[test]
    fn a_code_moves_the_value_and_the_step() {
        // By hand from the paper: step 16 gives 2, and 4, 8 and 16 by bit.
        for (code, value, place) in [(0, 2, 0), (1, 6, 0), (2, 10, 0), (4, 18, 2), (7, 30, 8)] {
            let mut up = Decoder::default();
            assert_eq!((up.next(code), up.place), (value, place));
            let mut down = Decoder::default();
            assert_eq!((down.next(code | 8), down.place), (-value, place));
        }
        // 34 after 7: 4 + 34 + 17 + 8, each without its fraction.
        let mut decoder = Decoder::default();
        decoder.next(7);
        assert_eq!((decoder.next(7), decoder.place), (30 + 63, 16));
        decoder.next(0);
        assert_eq!(decoder.place, 15);
    }

    #[test]
    fn the_value_and_the_step_stay_in_their_ranges() {
        let mut decoder = Decoder::default();
        for _ in 0..20 {
            decoder.next(7);
        }
        assert_eq!((decoder.value, decoder.place), (2047, 48));
        for _ in 0..20 {
            decoder.next(15);
        }
        assert_eq!((decoder.value, decoder.place), (-2048, 48));
        for _ in 0..60 {
            decoder.next(0);
        }
        assert_eq!(decoder.place, 0);
    }

    #[test]
    fn a_wave_comes_back() {
        let wave: Vec<i32> = (0..4_000)
            .map(|i| (1_500.0 * (TAU * 440.0 * f64::from(i) / 15_625.0).sin()) as i32)
            .collect();
        let mut decoder = Decoder::default();
        let back: Vec<i32> = encode(&wave)
            .iter()
            .flat_map(|byte| [byte & 15, byte >> 4])
            .map(|code| decoder.next(code))
            .collect();
        assert_eq!(back.len(), wave.len());
        // Without the first milliseconds, in which the step grows.
        let (mut error, mut power) = (0.0, 0.0);
        for (a, b) in wave.iter().zip(&back).skip(100) {
            error += f64::from(a - b).powi(2);
            power += f64::from(*a).powi(2);
        }
        let ratio = 10.0 * (power / error).log10();
        println!("signal to noise {ratio:.1} dB");
        assert!(ratio > 30.0, "{ratio}");
    }

    #[test]
    fn the_filter_is_the_one_of_the_circuit() {
        // In dB, worked out from the circuit apart from this program, with the
        // one pole of 281.5 Hz. The bilinear transform bends the highest a little.
        for (frequency, expected) in [
            (281.5, -3.0),
            (1_000.0, -0.5),
            (2_000.0, -1.0),
            (4_000.0, -5.3),
            (7_800.0, -17.3),
        ] {
            let measured = 20.0 * gain(frequency).log10();
            assert!(
                (measured - expected).abs() < 0.5 + frequency / 7_800.0,
                "{frequency}: {measured}"
            );
        }
    }

    /// What the chip gives, one level for each of its samples.
    fn levels(voice: &mut Voice, samples: usize) -> Vec<f64> {
        let mut levels = Vec::new();
        for _ in 0..samples {
            for _ in 0..voice.period {
                voice.next();
            }
            levels.push(voice.level);
        }
        levels
    }

    #[test]
    fn the_low_half_is_first_and_the_last_byte_goes_on() {
        let mut voice = Voice::new();
        voice.play(true);
        assert_eq!(levels(&mut voice, 3), [0.0; 3]);
        voice.take(0xF7);
        // +30, then -(4 + 34 + 17 + 8), then the same byte again.
        let heard = levels(&mut voice, 3);
        assert_eq!(heard[..2], [28.0, -36.0]);
        assert!(heard[2] > 0.0);
    }

    #[test]
    fn the_end_keeps_the_level_and_the_start_does_not() {
        let mut voice = Voice::new();
        voice.play(true);
        voice.take(0x77);
        levels(&mut voice, 2);
        voice.play(false);
        voice.take(0x77);
        assert_eq!(levels(&mut voice, 2), [92.0; 2]);
        // It falls silent all the same, behind the capacitors.
        for _ in 0..RATE {
            voice.next();
        }
        assert!(voice.is_asleep());
        voice.play(true);
        assert!(!voice.is_asleep());
        assert_eq!(levels(&mut voice, 1), [0.0]);
    }

    #[test]
    fn a_byte_too_many_takes_the_place_of_the_newest() {
        let mut voice = Voice::new();
        voice.play(true);
        for byte in [1, 2, 3, 4] {
            voice.take(byte);
        }
        assert_eq!((voice.count, voice.waiting), (2, [1, 4]));
    }

    #[test]
    fn the_speeds_are_whole_samples() {
        let mut voice = Voice::new();
        for (rate, period) in [
            (15_625, 4),
            (10_416, 6),
            (7_812, 8),
            (5_208, 12),
            (3_906, 16),
            (0, RATE),
            (u32::MAX, 1),
        ] {
            voice.set_rate(rate);
            assert_eq!(voice.period, period);
        }
    }
}
