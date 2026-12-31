//! The YM2151 (OPM) of `ymfm_oxide`, a Rust version of Aaron Giles' ymfm.
//!
//! From <https://github.com/neetandev/neetan>, `crates/ymfm_oxide`, commit
//! 078abd9. The other chips, the saving of states and what only they need are
//! left out; what is here has not been changed otherwise. LICENSE has the terms
//! (3-clause BSD).

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod fm;
mod helpers;
mod opm;
mod tables;

/// What the other FM chips of Yamaha have in common with this one, for the
/// YMF288 of `xnr-sound`. Added here: only the visibility is not upstream's.
pub mod shared {
    pub use crate::fm::{S_ALGORITHM_OPS as ALGORITHM_OPS, effective_rate};
    pub use crate::tables::{
        abs_sin_attenuation, attenuation_increment, attenuation_to_volume, detune_adjustment,
    };
}

use fm::{FmEngine, FmRegisters};
use opm::OpmRegisters;

/// Two-channel output sample: `data[0]` is the left output and `data[1]` is the
/// right output. Values are signed 32-bit integers.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct YmfmOutput2 {
    /// Per-channel sample data: `[FM_L, FM_R]`.
    pub data: [i32; 2],
}

/// Timer change requested by a YMFM chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum YmfmTimerUpdate {
    /// Cancel the timer.
    Cancel,
    /// Schedule the timer after the given number of chip input clocks.
    Schedule(u32),
}

/// Yamaha YM2151 authoritative state and emulator.
#[derive(Clone)]
pub struct Ym2151 {
    fm: FmEngine<OpmRegisters>,
    address: u8,
    ct_state: u8,
    ct_update: Option<u8>,
}

impl Ym2151 {
    /// Creates a new YM2151 instance.
    pub fn new() -> Self {
        Self {
            fm: FmEngine::new(),
            address: 0,
            ct_state: 0,
            ct_update: None,
        }
    }

    /// Resets the FM engine. The CT output lines keep their levels.
    pub fn reset(&mut self) {
        self.fm.reset();
    }

    /// Returns the output sample rate in Hz for the given `input_clock` in Hz.
    ///
    /// The OPM has a fixed prescaler of 2 and 32 operators, so the native FM
    /// rate is `input_clock / (prescale * 32)`.
    pub fn sample_rate(&self, input_clock: u32) -> u32 {
        input_clock / (OpmRegisters::OPERATORS as u32 * self.fm.clock_prescale())
    }

    /// Reads the chip status register.
    pub fn read_status(&mut self, busy: bool) -> u8 {
        let mut result =
            self.fm.status() & (OpmRegisters::STATUS_TIMERA | OpmRegisters::STATUS_TIMERB);
        if busy {
            result |= OpmRegisters::STATUS_BUSY;
        }
        result
    }

    /// Latches the register address for a subsequent
    /// [`write_data`](Self::write_data).
    pub fn write_address(&mut self, data: u8) -> u32 {
        self.address = data;
        0
    }

    /// Writes a value to the previously addressed register.
    pub fn write_data(&mut self, data: u8) -> u32 {
        if self.address == 0x1B {
            let ct = (data >> 6) & 3;
            if ct != self.ct_state {
                self.ct_state = ct;
                self.ct_update = Some(ct);
            }
        }
        self.fm.write(self.address as u16, data);
        32 * self.fm.clock_prescale()
    }

    /// Generates audio samples into `output`.
    ///
    /// Each sample is a stereo `[left, right]` pair.
    pub fn generate(&mut self, output: &mut [YmfmOutput2]) {
        for out in output.iter_mut() {
            self.fm.clock(OpmRegisters::ALL_CHANNELS);

            // OPM is full 14-bit with no intermediate clipping
            out.data = [0; 2];
            self.fm
                .output_mut(&mut out.data, 0, 32767, OpmRegisters::ALL_CHANNELS);

            // the YM2151 uses an external DAC (YM3012) with mantissa/exponent
            // format; simulate the truncation with a 10.3 float round trip
            out.data[0] = helpers::roundtrip_fp(out.data[0]) as i32;
            out.data[1] = helpers::roundtrip_fp(out.data[1]) as i32;
        }
    }

    /// Notifies the chip that the specified timer has expired.
    pub fn timer_expired(&mut self, timer_id: u32) {
        self.fm.engine_timer_expired(timer_id);
    }

    /// Returns and clears the pending update for a timer.
    pub fn take_timer_update(&mut self, timer_id: u8) -> Option<YmfmTimerUpdate> {
        self.fm.take_timer_update(timer_id)
    }

    /// Returns and clears the pending IRQ output update.
    pub fn take_irq_update(&mut self) -> Option<bool> {
        self.fm.take_irq_update()
    }

    /// Returns whether the chip IRQ output is currently asserted.
    pub fn irq_asserted(&self) -> bool {
        self.fm.irq_asserted()
    }

    /// Returns the current CT output pair; bit 0 is register 0x1B bit 6 and
    /// bit 1 is register 0x1B bit 7.
    pub fn ct_state(&self) -> u8 {
        self.ct_state
    }

    /// Returns and clears the pending CT output update.
    pub fn take_ct_update(&mut self) -> Option<u8> {
        self.ct_update.take()
    }
}

impl Default for Ym2151 {
    fn default() -> Self {
        Self::new()
    }
}
