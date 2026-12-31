//! How time goes on for the devices, and what they ask of the CPU.
//!
//! Devices live in cycles of 10 MHz. Where each rule comes from is in
//! `docs/device-sources.md`, under the fifth rewriting.

use crate::crtc::Raster;
use crate::dmac::Dmac;
use crate::sound::SoundChange;
use crate::{crtc, RamBus};

/// Between two turns of the DMA controller for the channels that ask by
/// themselves.
const DMA_TURN: i32 = 200;
/// A byte of a disk at 500 kbit/s.
const DISK_BYTE: i32 = 160;
/// Clocks that the CPU needs to begin with an interrupt.
const ACCEPT_CLOCKS: i32 = 44;

const FLOPPY: usize = 0;
const MERCURY: usize = 2;
const ADPCM: usize = 3;
/// While the DMA controller moves a byte to the ADPCM, a 68000 can not use the
/// bus: 12.1 cycles a byte, in 1/40 of a cycle. That is what a loop in RAM
/// loses in XEiJ 0.26.10.08 at 10 MHz while IOCS `_ADPCMOUT` plays.
const ADPCM_STEAL40: u32 = 484;
const CHANNELS: usize = 4;

/// Where the beam is, and who comes next. All in cycles of 10 MHz.
#[derive(Debug, Clone)]
pub struct Pace {
    line: i32,
    /// Since the frame began.
    beam: i32,
    /// Until the next turn of any device.
    left: i32,
    /// Until the DMA controller has its turn, and until the disk has a byte.
    dma: i32,
    disk: i32,
    /// Time that the timers and the clock have not had yet.
    owed: i32,
    /// The same for the devices that have their turn after each line.
    owed_line: i32,
}

xnr_types::keep!(Pace {
    line,
    beam,
    left,
    dma,
    disk,
    owed,
    owed_line,
});

impl Default for Pace {
    fn default() -> Self {
        Self {
            line: 0,
            beam: 0,
            left: 1,
            dma: DMA_TURN,
            disk: DISK_BYTE,
            owed: 0,
            owed_line: 0,
        }
    }
}

impl Pace {
    pub fn beam(&self) -> i32 {
        self.beam
    }

    /// Whether a machine can be there. A state from a file need not be.
    pub fn is_sound(&self) -> bool {
        let turns = [self.left, self.owed, self.dma, self.disk];
        // The last line of the longest frame ends after at most this many.
        const LONGEST: i32 = 1024 * crtc::VSYNC_HIGH;
        (0..1024).contains(&self.line)
            && turns
                .iter()
                .all(|turn| (-DMA_TURN..=DMA_TURN).contains(turn))
            && (0..=LONGEST).contains(&self.beam)
            && (0..=LONGEST).contains(&self.owed_line)
    }

    fn pass(&mut self, cycles: i32) {
        for since in [&mut self.beam, &mut self.owed, &mut self.owed_line] {
            *since += cycles;
        }
        for until in [&mut self.left, &mut self.dma, &mut self.disk] {
            *until -= cycles;
        }
    }
}

impl RamBus {
    /// The CPU has worked for so many of its cycles.
    pub fn advance_mfp(&mut self, cycles: i32) {
        if cycles <= 0 {
            return;
        }
        if self.clock_mhz == 10 {
            return self.pass(cycles);
        }
        let tenths = self.clock_rem + i64::from(cycles) * 10;
        let clock = i64::from(self.clock_mhz);
        self.clock_rem = tenths % clock;
        self.pass((tenths / clock) as i32);
    }

    /// Cycles of the CPU until a device has its turn, at least 1.
    pub fn slice_left(&self) -> i32 {
        let left = i64::from(self.pace.left.max(1));
        if self.clock_mhz == 10 {
            return left as i32;
        }
        let tenths = left * i64::from(self.clock_mhz) - self.clock_rem;
        ((tenths + 9) / 10).max(1) as i32
    }

    fn pass(&mut self, mut cycles: i32) {
        while cycles > 0 {
            let step = cycles.min(self.pace.left.max(1));
            self.pace.pass(step);
            self.elapsed += step as u64;
            cycles -= step;
            if self.pace.left <= 0 {
                self.take_turns();
            }
        }
    }

    fn raster(&self) -> Raster {
        self.crtc
            .as_ref()
            .map_or_else(Raster::default, crtc::Crtc::raster)
    }

    fn disk_waits(&self) -> bool {
        self.fdc.as_ref().is_some_and(|fdc| fdc.wants_data())
    }

    fn take_turns(&mut self) {
        self.settle();
        if self.pace.dma <= 0 {
            self.pace.dma = DMA_TURN;
            for channel in 0..CHANNELS {
                // The disk has a pace of its own.
                if channel != FLOPPY || !self.disk_waits() {
                    self.turn_dma(channel);
                }
            }
        }
        if self.pace.disk <= 0 {
            self.pace.disk = DISK_BYTE;
            if self.disk_waits() {
                self.turn_dma(FLOPPY);
            }
        }
        self.play_mercury();
        while self.pace.beam >= self.raster().line_end(self.pace.line) {
            self.finish_line();
        }
        let mut left = self.raster().line_end(self.pace.line) - self.pace.beam;
        left = left.min(self.pace.dma);
        if self.disk_waits() {
            left = left.min(self.pace.disk);
        }
        if let Some(mercury) = &self.mercury {
            left = left.min(mercury.until(self.elapsed));
        }
        self.pace.left = left.max(1);
    }

    /// The frames of the Mercury Unit that are due. When it has none left it
    /// asks the DMA controller for words, at most the four bytes of a frame.
    fn play_mercury(&mut self) {
        let now = self.elapsed;
        while self.mercury.as_ref().is_some_and(|unit| unit.is_due(now)) {
            for _ in 0..4 {
                if self.mercury.as_ref().is_some_and(|unit| !unit.is_empty()) {
                    break;
                }
                self.mercury_asks = true;
                self.turn_dma(MERCURY);
                self.mercury_asks = false;
            }
            if let Some((left, right)) = self.mercury.as_mut().and_then(|unit| unit.next_frame()) {
                self.hear(SoundChange::Pcm(left, right));
            }
        }
    }

    /// Give the timers and the clock the time up to now.
    pub(crate) fn settle(&mut self) {
        let cycles = std::mem::take(&mut self.pace.owed);
        if cycles <= 0 {
            return;
        }
        if let Some(rtc) = &mut self.rtc {
            rtc.advance(cycles);
        }
        if let Some(mfp) = &mut self.mfp {
            let frame = self
                .crtc
                .as_ref()
                .map_or(crtc::VSYNC_NORM, crtc::Crtc::vertical_cycles);
            mfp.step_cycles(cycles, frame);
        }
        if self.mercury.as_mut().is_some_and(|unit| unit.pass(cycles)) {
            self.hear(SoundChange::OpnTimerA);
        }
        let Some((asks, timer_a)) = self.opm.as_mut().map(|opm| opm.pass(cycles)) else {
            return;
        };
        if let Some(mfp) = self.mfp.as_mut().filter(|_| asks) {
            mfp.sound();
        }
        if timer_a {
            self.hear(SoundChange::TimerA);
        }
    }

    /// The beam leaves a line and begins the next one.
    fn finish_line(&mut self) {
        let raster = self.raster();
        let line = self.pace.line;
        if let Some(mfp) = &mut self.mfp {
            mfp.end_line(line, &raster);
        }
        self.draw_line(line);
        self.pass_line();
        self.pace.line += 1;
        if self.pace.line >= raster.lines {
            self.pace.line = 0;
            self.pace.beam -= raster.line_end(line);
            self.frames += 1;
            self.end_engine_frame();
        }
        // The DMA of the sound can have written the registers.
        let raster = self.raster();
        if let Some(mfp) = &mut self.mfp {
            mfp.begin_line(self.pace.line, &raster);
        }
        let done = self
            .crtc
            .as_mut()
            .and_then(|crtc| crtc.begin_line(self.pace.line));
        if let (Some(area), Some(gvram)) = (done, &mut self.gvram) {
            gvram.clear(area);
        }
    }

    /// The devices that have their turn after each line.
    fn pass_line(&mut self) {
        let cycles = std::mem::take(&mut self.pace.owed_line);
        if let Some(scc) = &mut self.scc {
            scc.pass(cycles);
        }
        if let Some(byte) = self.midi.as_mut().and_then(|midi| midi.pass(cycles)) {
            self.hear(SoundChange::Midi(byte));
        }
        let bytes = self.adpcm.as_mut().map_or(0, |adpcm| adpcm.pass(cycles));
        for _ in 0..bytes {
            self.adpcm_asks = true;
            if self.turn_dma(ADPCM) {
                self.steal_for_dma(ADPCM_STEAL40);
            }
            self.adpcm_asks = false;
        }
    }

    pub(crate) fn draw_line(&mut self, line: i32) {
        let (Some(screen), Some(crtc)) = (&mut self.screen, &self.crtc) else {
            return;
        };
        let (Some(video), Some(sprite)) = (&self.video, &self.sprite) else {
            return;
        };
        let (Some(gvram), Some(text)) = (&self.gvram, &self.tvram) else {
            return;
        };
        let Some(system) = &self.system else {
            return;
        };
        let devices = crate::screen::Devices {
            crtc,
            video,
            sprite,
            graphic: gvram.words(),
            text,
            contrast: system.contrast(),
        };
        screen.pass_line(line, &devices);
    }

    /// Whether the channel moved anything.
    fn turn_dma(&mut self, channel: usize) -> bool {
        let mut moved = false;
        self.with_dmac(|dmac, bus| {
            moved = dmac.turn(channel, bus);
        });
        moved
    }

    /// The controller leaves the bus while it works on it. The end of channel 0
    /// is the end of the transfer for the floppy controller too.
    pub(crate) fn with_dmac(&mut self, work: impl FnOnce(&mut Dmac, &mut Self)) {
        let Some(mut dmac) = self.dmac.take() else {
            return;
        };
        let was_done = dmac.is_done(FLOPPY);
        self.dma_works = true;
        work(&mut dmac, self);
        self.dma_works = false;
        let is_done = dmac.is_done(FLOPPY);
        self.dmac = Some(dmac);
        if let Some(fdc) = self.fdc.as_mut().filter(|_| is_done && !was_done) {
            fdc.terminal_count();
        }
        self.hear_fdc();
    }

    /// The highest level that a device asks for.
    pub fn pending_interrupt(&self) -> Option<u8> {
        if !self.deliver_interrupts {
            return None;
        }
        (1..=6).rev().find(|&level| self.asks(level))
    }

    fn asks(&self, level: u8) -> bool {
        match level {
            6 => self.mfp.as_ref().is_some_and(|mfp| mfp.has_pending()),
            5 => self.scc.as_ref().is_some_and(|scc| scc.has_interrupt()),
            4 => {
                self.midi.as_ref().is_some_and(|midi| midi.has_interrupt())
                    || self
                        .mercury
                        .as_ref()
                        .is_some_and(|unit| unit.has_interrupt())
            }
            3 => self.dmac.as_ref().is_some_and(|dmac| dmac.has_interrupt()),
            1 => self.ioc.as_ref().is_some_and(|ioc| ioc.has_interrupt()),
            _ => false,
        }
    }

    /// The vector of the device at `level`. `None` when none asks, or when the
    /// device leaves the vector to the CPU.
    pub fn acknowledge_interrupt(&mut self, level: u8) -> Option<u8> {
        if !self.asks(level) {
            return None;
        }
        match level {
            6 => self.mfp.as_mut()?.acknowledge(),
            5 => self.scc.as_ref()?.interrupt_vector(),
            4 => match self.midi.as_mut().filter(|midi| midi.has_interrupt()) {
                Some(midi) => midi.acknowledge(),
                None => Some(self.mercury.as_mut()?.acknowledge()),
            },
            3 => self.dmac.as_mut()?.acknowledge(),
            _ => self.ioc.as_mut()?.acknowledge(),
        }
    }

    /// The CPU goes to the routine of an interrupt. The manual has one time for
    /// all of them.
    pub fn note_interrupt_accept(&mut self, _vector: u8) {
        self.advance_mfp(ACCEPT_CLOCKS);
    }
}
