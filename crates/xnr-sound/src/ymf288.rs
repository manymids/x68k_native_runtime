//! The sound of the YMF288 (OPN3-L) of the Mercury Unit: six channels of FM and
//! three of SSG, 8 MHz / 144 samples in a second.
//!
//! Moved from `src/x68k_ymf288.goose` of `goose_sharp_x68000`
//! (GPL-2.0-or-later). The tables of the FM are those of `ymfm-opm`.

use ymfm_opm::shared::{
    abs_sin_attenuation, attenuation_increment, attenuation_to_volume, detune_adjustment,
    effective_rate, ALGORITHM_OPS,
};

const QUIET: u32 = 0x380;

const LFO_PERIODS: [u8; 8] = [108, 77, 71, 67, 62, 44, 8, 5];
const AM_SHIFTS: [u32; 4] = [8, 3, 1, 0];
const PM_STEPS: [[u32; 8]; 8] = [
    [0, 0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 1, 1, 1, 1],
    [0, 0, 0, 1, 1, 1, 2, 2],
    [0, 0, 1, 1, 2, 2, 3, 3],
    [0, 0, 1, 2, 2, 2, 3, 4],
    [0, 0, 2, 3, 4, 4, 5, 6],
    [0, 0, 4, 6, 8, 8, 10, 12],
    [0, 0, 8, 12, 16, 16, 20, 24],
];
const SSG_LEVELS: [i32; 32] = [
    0, 0, 28, 35, 42, 50, 60, 72, 86, 102, 122, 145, 173, 206, 246, 293, 349, 416, 495, 590, 703,
    837, 997, 1188, 1415, 1685, 2007, 2390, 2847, 3391, 4039, 4095,
];

#[derive(Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    #[default]
    Release,
}

#[derive(Clone, Copy)]
struct Operator {
    phase: u32,
    attenuation: u32,
    stage: Stage,
    inverted: bool,
    was_held: bool,
    /// Bit 0 for register `$28` and bit 2 for timer A.
    held: u8,
    frequency: u32,
    detune: i32,
    multiple: u32,
    total_level: u32,
    sustain: u32,
    /// Attack, decay, sustain and release.
    rates: [u32; 4],
}

impl Default for Operator {
    fn default() -> Self {
        Self {
            phase: 0,
            attenuation: 0x3FF,
            stage: Stage::Release,
            inverted: false,
            was_held: false,
            held: 0,
            frequency: 0,
            detune: 0,
            multiple: 1,
            total_level: 0,
            sustain: 0,
            rates: [0; 4],
        }
    }
}

#[derive(Clone, Default)]
struct Ssg {
    sub: u32,
    counts: [u16; 3],
    outputs: [bool; 3],
    noise_count: u8,
    noise: u32,
    envelope_count: u16,
    envelope_step: u8,
    envelope_holds: bool,
    envelope_way: i32,
    envelope: i32,
}

#[derive(Clone)]
pub(crate) struct Ymf288 {
    registers: [u8; 512],
    frequency_high: [u8; 6],
    special_high: [u8; 3],
    frequencies: [u32; 6],
    special: [u32; 3],
    operators: [[Operator; 4]; 6],
    /// What the first operator of each channel put out, for its feedback.
    feedback: [[i32; 3]; 6],
    clock: u32,
    lfo_count: u8,
    lfo_step: u8,
    changed: bool,
    since_prepared: u32,
    active: u8,
    ssg: Ssg,
}

/// Where the registers of an operator are. They are in the order 1, 3, 2, 4.
fn operator_at(channel: usize, operator: usize) -> usize {
    channel / 3 * 0x100 + [0, 8, 4, 12][operator] + channel % 3
}

fn channel_at(channel: usize) -> usize {
    channel / 3 * 0x100 + channel % 3
}

fn key_code(frequency: u32) -> u32 {
    let block = frequency >> 11 & 7;
    let [f11, f10, f9, f8] = [10, 9, 8, 7].map(|at| frequency >> at & 1);
    let low = f11 & (f10 | f9 | f8) | (f11 ^ 1) & f10 & f9 & f8;
    block << 2 | f11 << 1 | low
}

fn phase_step(operator: &Operator, sensitivity: u32, lfo: u32) -> u32 {
    let block = operator.frequency >> 11 & 7;
    let mut number = (operator.frequency & 0x7FF) << 1;
    if sensitivity != 0 {
        let quarter = (lfo & 7) as usize;
        let at = if lfo & 8 != 0 { 7 - quarter } else { quarter };
        let base = PM_STEPS[sensitivity as usize][at];
        let delta: u32 = (0..5)
            .filter(|shift| number & (0x800 >> shift) != 0)
            .map(|shift| base >> shift)
            .sum();
        number = if lfo & 16 != 0 {
            number.wrapping_sub(delta)
        } else {
            number.wrapping_add(delta)
        } & 0xFFF;
    }
    let step = ((number << block) >> 2).wrapping_add_signed(operator.detune) & 0x1FFFF;
    (step * operator.multiple) >> 1
}

impl Operator {
    fn attack(&mut self, shape: u8, again: bool) {
        if self.stage == Stage::Attack {
            return;
        }
        self.stage = Stage::Attack;
        if !again {
            self.inverted = shape & 0x0C == 0x0C;
            self.phase = 0;
        }
        if self.rates[0] >= 62 {
            self.attenuation = 0;
        }
    }

    fn clock(&mut self, shape: u8, clock: u32, sensitivity: u32, lfo: u32) {
        let shaped = shape & 0x08 != 0;
        if !shaped {
            self.inverted = false;
        } else if self.attenuation & 0x200 != 0 {
            let mode = shape & 7;
            if mode & 1 != 0 {
                self.inverted = (mode >> 2 ^ mode >> 1) & 1 != 0;
                if self.stage != Stage::Attack {
                    self.attenuation = if self.inverted { 0x200 } else { 0x3FF };
                }
            } else {
                self.inverted ^= mode & 2 != 0;
                if matches!(self.stage, Stage::Decay | Stage::Sustain) {
                    self.attack(shape, true);
                }
                if mode & 2 == 0 {
                    self.phase = 0;
                }
            }
            if self.stage == Stage::Release {
                self.attenuation = 0x3FF;
            }
        }
        if clock & 3 == 0 {
            if self.stage == Stage::Attack && self.attenuation == 0 {
                self.stage = Stage::Decay;
            }
            if self.stage == Stage::Decay && self.attenuation >= self.sustain {
                self.stage = Stage::Sustain;
            }
            let rate = self.rates[self.stage as usize];
            let shift = rate >> 2;
            let counted = (clock >> 2).wrapping_shl(shift);
            if counted & 0x7FF == 0 {
                let index = counted >> shift.max(11) & 7;
                let step = attenuation_increment(rate, index);
                if self.stage == Stage::Attack {
                    if rate < 62 {
                        let change = ((!self.attenuation).wrapping_mul(step) as i32) >> 4;
                        self.attenuation = self.attenuation.wrapping_add_signed(change) & 0xFFFF;
                    }
                } else {
                    let mut next = self.attenuation;
                    if !shaped {
                        next += step;
                    } else if next < 0x200 {
                        next += 4 * step;
                    }
                    self.attenuation = next.min(0x3FF);
                }
            }
        }
        self.phase = self.phase.wrapping_add(phase_step(self, sensitivity, lfo));
    }

    fn output(&self, modulation: i32, tremolo: Option<u32>) -> i32 {
        if self.attenuation > QUIET {
            return 0;
        }
        let phase = (self.phase >> 10).wrapping_add_signed(modulation);
        let mut attenuation = self.attenuation;
        if self.inverted {
            attenuation = 0x200u32.wrapping_sub(attenuation) & 0x3FF;
        }
        attenuation += tremolo.unwrap_or(0) + self.total_level;
        let volume =
            attenuation_to_volume(abs_sin_attenuation(phase) + (attenuation.min(0x3FF) << 2))
                as i32;
        if phase & 0x200 != 0 {
            -volume
        } else {
            volume
        }
    }
}

impl Ssg {
    fn restart_envelope(&mut self, shape: u8) {
        self.envelope_count = 0;
        self.envelope_step = 0;
        self.envelope_holds = false;
        (self.envelope, self.envelope_way) = if shape & 4 != 0 { (0, 1) } else { (31, -1) };
    }

    fn clock(&mut self, registers: &[u8; 512]) {
        for channel in 0..3 {
            let period =
                u16::from(registers[channel * 2]) | u16::from(registers[channel * 2 + 1] & 15) << 8;
            self.counts[channel] += 1;
            if self.counts[channel] >= period.max(1) {
                self.counts[channel] = 0;
                self.outputs[channel] ^= true;
            }
        }
        self.noise_count += 1;
        if self.noise_count >= (registers[6] & 31).max(1) {
            self.noise_count = 0;
            let bit = (self.noise ^ self.noise >> 3) & 1;
            self.noise = self.noise >> 1 | bit << 16;
        }
        if self.envelope_holds {
            return;
        }
        let period = u16::from_le_bytes([registers[11], registers[12]]);
        self.envelope_count = self.envelope_count.saturating_add(1);
        if self.envelope_count < period.max(1) {
            return;
        }
        self.envelope_count = 0;
        if self.envelope_step < 31 {
            self.envelope_step += 1;
            self.envelope += self.envelope_way;
            return;
        }
        let shape = registers[13] & 15;
        if shape & 8 == 0 {
            self.envelope = 0;
            self.envelope_holds = true;
        } else if shape & 1 != 0 {
            self.envelope_holds = true;
            self.envelope = if (shape & 2 != 0) != (shape & 4 != 0) {
                31
            } else {
                0
            };
        } else if shape & 2 != 0 {
            self.envelope_way = -self.envelope_way;
            self.envelope_step = 0;
        } else {
            self.envelope_step = 0;
            self.envelope = if shape & 4 != 0 { 0 } else { 31 };
        }
    }

    fn sample(&mut self, registers: &[u8; 512]) -> i32 {
        // It counts 9 times in 4 samples of the FM.
        self.sub += 9;
        while self.sub >= 4 {
            self.sub -= 4;
            self.clock(registers);
        }
        let mixer = registers[7];
        let noise = self.noise & 1 != 0;
        let sum: i32 = (0..3)
            .map(|channel| {
                let tone_off = mixer >> channel & 1 != 0;
                let noise_off = mixer >> (channel + 3) & 1 != 0;
                let is_high = (tone_off || self.outputs[channel]) && (noise_off || noise);
                let level = registers[8 + channel];
                let at = if level & 0x10 != 0 {
                    self.envelope.clamp(0, 31) as usize
                } else {
                    usize::from(level & 15) * 2 + 1
                };
                if is_high {
                    SSG_LEVELS[at]
                } else {
                    -SSG_LEVELS[at]
                }
            })
            .sum();
        sum >> 1
    }
}

impl Ymf288 {
    pub fn new() -> Self {
        let mut registers = [0; 512];
        registers[0x07] = 0x3F;
        for channel in 0..6 {
            registers[channel_at(channel) + 0xB4] = 0xC0;
        }
        Self {
            registers,
            frequency_high: [0; 6],
            special_high: [0; 3],
            frequencies: [0; 6],
            special: [0; 3],
            operators: [[Operator::default(); 4]; 6],
            feedback: [[0; 3]; 6],
            clock: 0,
            lfo_count: 0,
            lfo_step: 0,
            changed: true,
            since_prepared: 0,
            active: 0,
            ssg: Ssg {
                noise: 1,
                envelope_holds: true,
                ..Ssg::default()
            },
        }
    }

    /// Bit 8 of `at` is the second bank.
    pub fn write(&mut self, at: u16, value: u8) {
        let at = usize::from(at) & 0x1FF;
        let (bank, register) = (at >> 8, at & 0xFF);
        self.registers[at] = value;
        match (bank, register) {
            (0, 0x0D) => self.ssg.restart_envelope(value & 15),
            (0, 0x28) => {
                self.changed = true;
                let channel = match value & 7 {
                    raw @ 0..=2 => usize::from(raw),
                    raw @ 4..=6 => usize::from(raw) - 1,
                    _ => return,
                };
                for (index, operator) in self.operators[channel].iter_mut().enumerate() {
                    operator.held = operator.held & !1 | (value >> (4 + index) & 1);
                }
            }
            (_, 0xA4..=0xA6) => self.frequency_high[bank * 3 + register - 0xA4] = value & 0x3F,
            (_, 0xA0..=0xA2) => {
                let channel = bank * 3 + register - 0xA0;
                self.frequencies[channel] =
                    u32::from(self.frequency_high[channel]) << 8 | u32::from(value);
                self.changed = true;
            }
            (0, 0xAC..=0xAE) => self.special_high[register - 0xAC] = value & 0x3F,
            (0, 0xA8..=0xAA) => {
                let slot = register - 0xA8;
                self.special[slot] = u32::from(self.special_high[slot]) << 8 | u32::from(value);
                self.changed = true;
            }
            _ => self.changed |= register >= 0x20,
        }
    }

    /// Timer A holds the keys of channel 3 for a moment.
    pub fn timer_a(&mut self) {
        for operator in &mut self.operators[2] {
            operator.held |= 4;
        }
        self.changed = true;
    }

    /// Take the registers to the operators. `true` when the channel sounds.
    fn prepare(&mut self, channel: usize) -> bool {
        let mut sounds = false;
        for index in 0..4 {
            let at = operator_at(channel, index);
            let register = |base: usize| u32::from(self.registers[at + base]);
            let mut frequency = self.frequencies[channel];
            if channel == 2 && self.registers[0x27] & 0xC0 != 0 && index < 3 {
                frequency = self.special[[1, 2, 0][index]];
            }
            let code = key_code(frequency);
            let scaled = code >> ((register(0x50) >> 6 & 3) ^ 3);
            let level = register(0x80) >> 4 & 15;
            let operator = &mut self.operators[channel][index];
            operator.frequency = frequency;
            operator.detune = detune_adjustment(register(0x30) >> 4 & 7, code);
            operator.multiple = ((register(0x30) & 15) * 2).max(1);
            operator.total_level = (register(0x40) & 0x7F) << 3;
            operator.sustain = (level | (level + 1) & 0x10) << 5;
            operator.rates = [
                (register(0x50) & 31) * 2,
                (register(0x60) & 31) * 2,
                (register(0x70) & 31) * 2,
                (register(0x80) & 15) * 4 + 2,
            ]
            .map(|rate| effective_rate(rate, scaled));
            let held = operator.held != 0;
            if held != operator.was_held {
                operator.was_held = held;
                if held {
                    operator.attack(self.registers[at + 0x90], false);
                } else if operator.stage != Stage::Release {
                    operator.stage = Stage::Release;
                    if operator.inverted {
                        operator.attenuation = 0x200u32.wrapping_sub(operator.attenuation) & 0x3FF;
                        operator.inverted = false;
                    }
                }
            }
            operator.held &= !4;
            sounds |= operator.stage != Stage::Release || operator.attenuation < QUIET;
        }
        sounds
    }

    /// The next sample, left and right.
    pub fn sample(&mut self) -> [i32; 2] {
        if self.changed || self.since_prepared >= 4096 {
            self.active = 0;
            for channel in 0..6 {
                if self.prepare(channel) {
                    self.active |= 1 << channel;
                }
            }
            self.changed = false;
            self.since_prepared = 0;
        } else {
            self.since_prepared += 1;
        }
        // The envelopes go on every third sample.
        self.clock = self.clock.wrapping_add(1);
        if self.clock & 3 == 3 {
            self.clock = self.clock.wrapping_add(1);
        }
        let lfo = self.registers[0x22];
        let has_lfo = lfo & 0x08 != 0;
        if has_lfo {
            self.lfo_count += 1;
            if self.lfo_count >= LFO_PERIODS[usize::from(lfo & 7)] {
                self.lfo_count = 0;
                self.lfo_step = (self.lfo_step + 1) & 127;
            }
        } else {
            self.lfo_count = 0;
            self.lfo_step = 0;
        }
        let step = u32::from(self.lfo_step);
        let tremolo = if step < 64 { step } else { 127 - step } * 2;
        for channel in 0..6 {
            let sensitivity = if has_lfo {
                u32::from(self.registers[channel_at(channel) + 0xB4] & 7)
            } else {
                0
            };
            let [_, previous, last] = self.feedback[channel];
            self.feedback[channel] = [previous, last, last];
            for index in 0..4 {
                let shape = self.registers[operator_at(channel, index) + 0x90];
                self.operators[channel][index].clock(shape, self.clock, sensitivity, step >> 2);
            }
        }

        let mut sides = [0; 2];
        for channel in 0..6 {
            if self.active >> channel & 1 == 0 {
                continue;
            }
            let pan = self.registers[channel_at(channel) + 0xB4];
            let joined = self.registers[channel_at(channel) + 0xB0];
            let amount = AM_SHIFTS[usize::from(pan >> 4 & 3)];
            let tremolo_of = |index| {
                (self.registers[operator_at(channel, index) + 0x60] & 0x80 != 0)
                    .then_some(tremolo >> amount)
            };
            let operators = &self.operators[channel];
            let feedback = u32::from(joined >> 3 & 7);
            let own = if feedback == 0 {
                0
            } else {
                (self.feedback[channel][0] + self.feedback[channel][1]) >> (10 - feedback)
            };
            let first = operators[0].output(own, tremolo_of(0));
            self.feedback[channel][2] = first;
            if pan & 0xC0 == 0 {
                continue;
            }
            let way = ALGORITHM_OPS[usize::from(joined & 7)];
            let mut out = [0; 8];
            out[1] = first;
            out[2] = operators[1].output(out[(way & 1) as usize] >> 1, tremolo_of(1));
            out[5] = out[1] + out[2];
            out[3] = operators[2].output(out[(way >> 1 & 7) as usize] >> 1, tremolo_of(2));
            out[6] = out[1] + out[3];
            out[7] = out[2] + out[3];
            let mut result = operators[3].output(out[(way >> 4 & 7) as usize] >> 1, tremolo_of(3));
            for (bit, index) in [(7, 1), (8, 2), (9, 3)] {
                if way >> bit & 1 != 0 {
                    result = (result + out[index]).clamp(-32768, 32767);
                }
            }
            // Bit 7 is the left and bit 6 the right.
            for (side, bit) in [0x80, 0x40].into_iter().enumerate() {
                if pan & bit != 0 {
                    sides[side] += result;
                }
            }
        }
        let ssg = self.ssg.sample(&self.registers);
        sides.map(|side| side + ssg)
    }
}
