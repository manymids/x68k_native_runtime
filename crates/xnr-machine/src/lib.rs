//! Guest bus for the 68000 profile.
//!
//! Physical addresses are the low 24 bits ([`AddressMask::MC68000`]). A larger
//! mask is not a substitute: Human68k keeps a tag in the upper byte, and
//! wrapping by the RAM size would turn that tag into a different RAM cell
//! (MEM-001). Addresses outside the installed RAM are bus errors. Odd word
//! and long accesses are delivered as bytes; the 68000 address error is the
//! CPU's exception, not a bus fault.

mod bus;
mod crtc;
mod dmac;
mod fdc;
mod gvram;
mod instrument;
mod ioc;
mod joystick;
mod mercury;
mod mfp;
mod midi;
mod olivia;
mod pace;
mod ppi;
mod rtc;
mod scc;
mod screen;
mod scsi;
mod sound;
mod sylvia;
mod system_port;
mod time;
mod watch;
#[cfg(test)]
mod wiring_tests;

pub use instrument::Messages;
pub use screen::Picture;
pub use sound::{SoundChange, SoundEvent};
pub use time::{ChargeError, ClockStop, TimePolicy, VirtualClock};
pub use watch::{Access, Watched};

use xnr_types::keep::{sum, Broken, Keep, Source};
use xnr_types::{keep, AddressMask, CpuModel, GuestAddr};

/// XVI-class main RAM: 2 MiB, the P0 baseline.
pub const XVI_RAM_BYTES: u32 = 2 * 1024 * 1024;

/// How much main RAM the guest has: whole MiB, up to where graphic VRAM is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuestMemory(u32);

impl GuestMemory {
    pub const MOST: Self = Self(12);

    pub fn megabytes(number: u32) -> Option<Self> {
        (1..=Self::MOST.0).contains(&number).then_some(Self(number))
    }

    pub fn bytes(self) -> u32 {
        self.0 << 20
    }
}

impl Default for GuestMemory {
    fn default() -> Self {
        Self(XVI_RAM_BYTES >> 20)
    }
}

/// What a machine is made of beyond its memory: the processor, and the
/// engines of X68030 Serenity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Hardware {
    pub cpu: CpuModel,
    /// Sylvia at `$EB7000`.
    pub sylvia: bool,
    /// Olivia at `$EB5000`.
    pub olivia: bool,
    /// The Mercury Unit at `$ECC000`.
    pub mercury: bool,
    /// Run the 68000 without the waits of the bus (the refresh of the DRAM
    /// and the slower devices), as XNR did before it had them.
    pub no_bus_waits: bool,
    /// MiB of the local memory of a 060turbo board (16, 32, 64 or 128). 0 is
    /// the board's 16. A model without the board has none.
    pub local_mib: u32,
}

impl From<CpuModel> for Hardware {
    fn from(cpu: CpuModel) -> Self {
        Self {
            cpu,
            ..Self::default()
        }
    }
}

/// A mapped access that the bus could not complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusError {
    /// Physical address after the profile mask, at the first byte of the access.
    pub address: GuestAddr,
}

/// Guest address of text VRAM. 1024×1024, four planes, 512 KiB.
pub const TVRAM_BASE: u32 = 0x00E0_0000;

/// `$E00000`–`$E7FFFF`.
pub const TVRAM_LEN: u32 = 0x8_0000;

/// Bytes from one plane to the next.
pub const TVRAM_PLANE: u32 = 0x2_0000;

/// Guest address of SRAM. `$ED0000`–`$ED3FFF`.
pub const SRAM_BASE: u32 = 0x00ED_0000;

/// 16384 bytes. A baseline boot starts with these bytes cleared.
pub const SRAM_LEN: u32 = 0x4000;

/// Guest address of the RP5C15. `$E8A000`–`$E8BFFF`.
pub const RTC_BASE: u32 = 0x00E8_A000;

/// 8192 bytes. Registers repeat every 32 bytes.
pub const RTC_LEN: u32 = 0x2000;

/// 2026-01-01 00:00:00, the baseline clock origin.
pub const RTC_EPOCH: i64 = 1_767_225_600;

/// Guest address of the CGROM window. `spec/layout/cgrom.yaml`.
pub const CGROM_BASE: u32 = 0x00F0_0000;

/// 786432 bytes, `$F00000`–`$FBFFFF`.
pub const CGROM_LEN: u32 = 786_432;

/// The image passed to [`RamBus::install_cgrom`] was not a baseline CGROM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CgromInstallError;

/// Guest address of the IPL ROM. `$FE0000`–`$FFFFFF`.
pub const IPL_BASE: u32 = 0x00FE_0000;

/// 131072 bytes.
pub const IPL_LEN: u32 = 0x2_0000;

/// Offset in the IPL image of the reset SSP and PC.
///
/// Those eight bytes are also readable at guest address 0 until a write into
/// installed RAM completes. The rest of the image is only at [`IPL_BASE`].
const IPL_VECTOR_OFF: usize = 0x1_0000;

/// The image passed to [`RamBus::install_ipl`] was not 131072 bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IplInstallError;

/// Big-endian guest memory. Main RAM is always present. The CGROM and IPL
/// windows are absent until installed, and a read of `$F00000` or `$FE0000`
/// is then a bus error. An installed window is read-only.
#[derive(Debug, Clone)]
pub struct RamBus {
    ram: Vec<u8>,
    mask: AddressMask,
    cgrom: Option<Vec<u8>>,
    tvram: Option<Vec<u8>>,
    sram: Option<Vec<u8>>,
    ipl: Option<Vec<u8>>,
    /// Small ROMs of the host's own: where each is, and what it holds.
    own_roms: Vec<(u32, Vec<u8>)>,
    reset_overlay: bool,
    rtc: Option<rtc::Rtc>,
    /// The keys that the host holds down, by their numbers.
    keys_down: u128,
    /// What the two joysticks show. A bit is 0 while its switch is held.
    joysticks: joystick::Joysticks,
    dmac: Option<dmac::Dmac>,
    fdc: Option<fdc::Fdc>,
    /// Cycles of 10 MHz since the machine began.
    elapsed: u64,
    /// Frames since the machine began.
    frames: u64,
    mfp: Option<mfp::Mfp>,
    scc: Option<scc::Scc>,
    crtc: Option<crtc::Crtc>,
    gvram: Option<gvram::Gvram>,
    /// The picture, for a host that wants one.
    screen: Option<screen::Screen>,
    /// What was done to the sound chips, when somebody listens.
    heard: Option<Vec<SoundEvent>>,
    /// YM2151 at `$E90000`.
    opm: Option<sound::Opm>,
    /// MSM6258 at `$E92000`.
    adpcm: Option<sound::Adpcm>,
    /// YM3802 at `$EAFA00`.
    midi: Option<midi::Midi>,
    /// The last value written to `$E86001`.
    area: Option<u8>,
    system: Option<system_port::SystemPort>,
    ppi: Option<ppi::Ppi>,
    ioc: Option<ioc::Ioc>,
    /// `$E82000`–`$E827FF`.
    video: Option<Vec<u8>>,
    /// `$EB0000`–`$EB081F`, and after them `$EB8000`–`$EBFFFF`.
    sprite: Option<Vec<u8>>,
    // Places that answer, with nothing behind them.
    has_printer_port: bool,
    has_sasi: bool,
    has_scsi: bool,
    has_rom_gap: bool,
    /// The MSM6258 waits for a byte, while the DMA controller has its turn.
    adpcm_asks: bool,
    /// The DMA controller has the bus.
    dma_works: bool,
    pace: pace::Pace,
    first_fault: Option<u32>,
    /// Whether the guest is told of interrupts yet.
    deliver_interrupts: bool,
    /// CPU clock in MHz (default 10; 10..=100). Peripheral timing stays on the
    /// 10 MHz reference clock; CPU cycles are scaled by `10 / clock_mhz`.
    clock_mhz: u32,
    /// Fractional remainder for CPU-to-10MHz cycle scaling.
    clock_rem: i64,
    /// Sylvia, the sprite engine of X68030 Serenity, at `$EB7000`.
    sylvia: Option<sylvia::Sylvia>,
    /// Olivia, its 3D engine, at `$EB5000`.
    olivia: Option<olivia::Olivia>,
    /// The Mercury Unit, at `$ECC000`.
    mercury: Option<mercury::Mercury>,
    /// Its PCM waits for a word, while the DMA controller has its turn.
    mercury_asks: bool,
    /// The last whole frame with what Olivia and Sylvia drew over it.
    finished: Option<Picture>,
    /// The processor that drives this bus. The bus itself keeps 24 address
    /// lines: the CPU adapter refuses what lies above them on a wide CPU.
    cpu_model: CpuModel,
    /// Whether the accesses of a 68000 wait as on the X68000.
    bus_waits: bool,
    /// Waits not yet paid, in 1/40 of a CPU cycle.
    owed_wait40: u32,
    /// Places whose accesses by the CPU a debugger looks for.
    watch: Option<Box<watch::Watch>>,
    /// The local memory of a 060turbo board at `$10000000`, which the CPU
    /// sees through 29 address lines and the DMA controller does not see.
    local: Option<Vec<u8>>,
}

impl RamBus {
    pub fn new(ram_bytes: u32, mask: AddressMask) -> Self {
        Self {
            ram: vec![0; ram_bytes as usize],
            mask,
            cgrom: None,
            tvram: None,
            sram: None,
            ipl: None,
            own_roms: Vec::new(),
            reset_overlay: false,
            rtc: None,
            keys_down: 0,
            joysticks: joystick::Joysticks::new(),
            dmac: None,
            fdc: None,
            elapsed: 0,
            frames: 0,
            mfp: None,
            scc: None,
            crtc: None,
            gvram: None,
            screen: None,
            heard: None,
            opm: None,
            adpcm: None,
            midi: None,
            area: None,
            system: None,
            ppi: None,
            ioc: None,
            video: None,
            sprite: None,
            has_printer_port: false,
            has_sasi: false,
            has_scsi: false,
            has_rom_gap: false,
            adpcm_asks: false,
            dma_works: false,
            pace: pace::Pace::default(),
            first_fault: None,
            deliver_interrupts: true,
            clock_mhz: 10,
            clock_rem: 0,
            sylvia: None,
            olivia: None,
            mercury: None,
            mercury_asks: false,
            finished: None,
            cpu_model: CpuModel::Mc68000,
            bus_waits: true,
            owed_wait40: 0,
            watch: None,
            local: None,
        }
    }

    /// 2 MiB of RAM, text VRAM, erased SRAM, and all devices behind a 24-bit bus. CGROM and IPL stay absent.
    pub fn xvi() -> Self {
        Self::xvi_with(GuestMemory::default())
    }

    /// [`RamBus::xvi`] with so much RAM.
    pub fn xvi_with(memory: GuestMemory) -> Self {
        let mut bus = Self::new(memory.bytes(), AddressMask::MC68000);
        bus.map_tvram();
        bus.map_sram();
        bus.map_rtc();
        bus.map_dmac();
        bus.map_fdc();
        bus.map_mfp();
        bus.map_scc();
        bus.map_crtc();
        bus.map_gvram();
        bus.map_opm();
        bus.map_midi();
        bus.map_area();
        bus.map_ioc();
        bus.map_pia();
        bus.map_video();
        bus.map_graphic();
        bus.map_printer();
        bus.map_adpcm();
        bus.map_sasi();
        bus.map_scsi();
        bus.map_rom_gap();
        bus
    }

    /// Address of the first CPU bus error, if one has been noted.
    pub fn first_fault(&self) -> Option<u32> {
        self.first_fault
    }

    pub fn note_fault(&mut self, address: u32) {
        if self.first_fault.is_none() {
            self.first_fault = Some(address);
        }
    }

    pub fn ram_len(&self) -> u32 {
        self.ram.len() as u32
    }

    /// Look for the accesses of the CPU at these places from now on, or at
    /// none.
    pub fn watch(&mut self, places: Vec<Watched>) {
        self.watch = (!places.is_empty()).then(|| Box::new(watch::Watch::new(places)));
    }

    /// The accesses that were seen since the last time, the first first.
    pub fn take_accesses(&mut self) -> Vec<Access> {
        self.watch
            .as_mut()
            .map(|watch| watch.take())
            .unwrap_or_default()
    }

    /// The CPU read or wrote `size` bytes from `address`.
    #[inline]
    pub fn note_access(&mut self, address: u32, size: u8, value: u32, is_write: bool) {
        if let Some(watch) = &mut self.watch {
            watch.note(address, size, value, is_write);
        }
    }

    /// Main RAM, guest address 0 at the first byte.
    pub fn ram(&self) -> &[u8] {
        &self.ram
    }

    pub fn has_cgrom(&self) -> bool {
        self.cgrom.is_some()
    }

    pub fn has_tvram(&self) -> bool {
        self.tvram.is_some()
    }

    pub fn has_ipl(&self) -> bool {
        self.ipl.is_some()
    }

    /// True while guest addresses 0..7 read the IPL reset vector.
    pub fn reset_overlay(&self) -> bool {
        self.reset_overlay
    }

    /// Map 512 KiB of text VRAM at [`TVRAM_BASE`]. A second call keeps the bytes.
    pub fn map_tvram(&mut self) {
        if self.tvram.is_none() {
            self.tvram = Some(vec![0; TVRAM_LEN as usize]);
        }
    }

    /// Map 16 KiB of SRAM at [`SRAM_BASE`]. A second call keeps the bytes.
    ///
    /// An erased SRAM chip reads as `$FF` before initialization. A zero fill is
    /// a stored value, not an empty chip, and IPL treats `$FFFF` as an absent
    /// expansion port.
    pub fn map_sram(&mut self) {
        if self.sram.is_none() {
            self.sram = Some(vec![0xFF; SRAM_LEN as usize]);
        }
    }

    /// Map the RTC at [`RTC_EPOCH`]. A second call keeps the current counter.
    pub fn map_rtc(&mut self) {
        if self.rtc.is_none() {
            self.rtc = Some(rtc::Rtc::at_epoch());
        }
    }

    /// Map the DMAC at `$E84000`. A second call keeps the registers.
    pub fn map_dmac(&mut self) {
        if self.dmac.is_none() {
            self.dmac = Some(dmac::Dmac::new());
        }
    }

    /// Map the MFP at `$E88000`. A second call keeps the registers.
    pub fn map_mfp(&mut self) {
        if self.mfp.is_none() {
            self.mfp = Some(mfp::Mfp::new());
        }
    }

    /// Map the SCC at `$E98000`. Channel B carries the mouse packet.
    pub fn map_scc(&mut self) {
        if self.scc.is_none() {
            self.scc = Some(scc::Scc::new());
        }
    }

    /// The place of the text screen that is shown at the top left. A program
    /// cannot read it: the registers read as zero.
    pub fn text_scroll(&self) -> (usize, usize) {
        let pair = |at| self.crtc.as_ref().map_or(0, |crtc| crtc.pair(at));
        (pair(0x14) as usize, pair(0x16) as usize)
    }

    /// Map the CRTC at `$E80000`. A second call keeps the registers.
    pub fn map_crtc(&mut self) {
        if self.crtc.is_none() {
            self.crtc = Some(crtc::Crtc::new());
        }
    }

    /// Map the floppy controller at `$E94000`. A second call keeps the image.
    pub fn map_fdc(&mut self) {
        if self.fdc.is_none() {
            self.fdc = Some(fdc::Fdc::new());
        }
    }

    /// Keep an XDF image in drive 0. The file itself is not stored in the crate.
    pub fn insert_xdf(&mut self, image: Vec<u8>) {
        if let Some(fdc) = self.fdc.as_mut() {
            fdc.insert_xdf(image);
        }
    }

    /// With `false`, a guest that has not installed a handler is not taken
    /// into an empty vector.
    pub fn set_interrupt_delivery(&mut self, enabled: bool) {
        self.deliver_interrupts = enabled;
    }

    /// A key goes down, or up with bit 7 set. `false` means that the keyboard
    /// lost it or that there is none.
    pub fn send_key(&mut self, code: u8) -> bool {
        let sent = self.mfp.as_mut().is_some_and(|mfp| mfp.send_key(code));
        if sent {
            let key = 1 << (code & 0x7F);
            if code & 0x80 == 0 {
                self.keys_down |= key;
            } else {
                self.keys_down &= !key;
            }
        }
        sent
    }

    /// Every key sent so far has reached the guest.
    pub fn keys_taken(&self) -> bool {
        self.mfp.as_ref().is_none_or(mfp::Mfp::keys_taken)
    }

    pub fn move_mouse(&mut self, across: i32, down: i32) {
        if let Some(scc) = self.scc.as_mut() {
            scc.move_mouse(across, down);
        }
    }

    /// Bit 0 is the left button and bit 1 the right one.
    pub fn press_mouse(&mut self, buttons: u8) {
        if let Some(scc) = self.scc.as_mut() {
            scc.press_mouse(buttons);
        }
    }

    /// The switches of a joystick that are held: up, down, left and right from
    /// bit 0, and the two buttons in bits 6 and 5.
    pub fn hold_joystick(&mut self, port: usize, held: u8) {
        self.joysticks.hold(port, held);
    }

    /// Frames shown since the machine began.
    pub fn frames(&self) -> u64 {
        self.frames
    }

    /// Cycles of 10 MHz in one frame as the CRTC is set now.
    pub fn frame_cycles(&self) -> i32 {
        self.crtc
            .as_ref()
            .map_or(crtc::VSYNC_NORM, crtc::Crtc::vertical_cycles)
    }

    /// Operands the DMA controller has moved. One access of the guest can move
    /// many, so whoever looks at the host's clock counts these too.
    pub fn dma_operands(&self) -> u64 {
        self.dmac.as_ref().map_or(0, dmac::Dmac::operands)
    }

    /// Cycles of 10 MHz since the machine began: the one virtual time.
    pub fn elapsed(&self) -> u64 {
        self.elapsed
    }

    /// Set the CPU operating clock in MHz (10..=100, default 10).
    pub fn set_clock_mhz(&mut self, mhz: u32) {
        self.clock_mhz = mhz.clamp(10, 100);
        self.clock_rem = 0;
    }

    /// The processor and the engines of `hardware`, and the clock of the
    /// processor.
    pub fn fit(&mut self, hardware: Hardware) {
        self.set_cpu_model(hardware.cpu);
        self.set_clock_mhz(hardware.cpu.default_clock_mhz());
        self.set_bus_waits(!hardware.no_bus_waits);
        if hardware.sylvia {
            self.map_sylvia();
        }
        if hardware.olivia {
            self.map_olivia();
        }
        if hardware.mercury {
            self.map_mercury();
        }
        if hardware.cpu.has_local_memory() {
            self.map_local_memory(if hardware.local_mib == 0 {
                xnr_types::LOCAL_MEMORY_SIZES[0]
            } else {
                hardware.local_mib
            });
        }
    }

    /// Map `mib` MiB of the local memory of a 060turbo board at
    /// `$10000000`, all zero. A second call makes it anew.
    pub fn map_local_memory(&mut self, mib: u32) {
        self.local = Some(vec![0; mib as usize * 0x10_0000]);
    }

    /// The local memory of a 060turbo board, if the machine has one.
    pub fn local_memory(&self) -> Option<&[u8]> {
        self.local.as_deref()
    }

    /// The local memory of a 060turbo board, to change.
    pub fn local_memory_mut(&mut self) -> Option<&mut [u8]> {
        self.local.as_deref_mut()
    }

    /// Map the Mercury Unit at `$ECC000`. A second call keeps the registers.
    pub fn map_mercury(&mut self) {
        let now = self.elapsed;
        self.mercury
            .get_or_insert_with(|| mercury::Mercury::new(now));
    }

    /// The processor of this machine. It does not change the clock.
    pub fn set_cpu_model(&mut self, model: CpuModel) {
        self.cpu_model = model;
    }

    pub fn cpu_model(&self) -> CpuModel {
        self.cpu_model
    }

    /// Let the accesses of a 68000 wait as on the X68000, or not.
    pub fn set_bus_waits(&mut self, on: bool) {
        self.bus_waits = on;
        self.owed_wait40 = 0;
    }

    pub fn bus_waits(&self) -> bool {
        self.bus_waits
    }

    /// The CPU makes `accesses` bus cycles at `address`. On the X68000 the
    /// 68000 waits there: for the refresh of the DRAM, and for the slower
    /// devices. A 68030 here has no waits.
    pub fn wait_for(&mut self, address: GuestAddr, accesses: u32) {
        if self.bus_waits && self.cpu_model == CpuModel::Mc68000 {
            self.owed_wait40 += bus::wait40(self.physical(address)) * accesses;
        }
    }

    /// The whole cycles of the waits since the last call. The rest of a
    /// cycle stays owed.
    pub fn take_waits(&mut self) -> i32 {
        let cycles = self.owed_wait40 / 40;
        self.owed_wait40 %= 40;
        cycles as i32
    }

    /// Current CPU operating clock in MHz.
    pub fn clock_mhz(&self) -> u32 {
        self.clock_mhz
    }

    /// Draw every line from now on. A machine draws nothing before this.
    pub fn show_screen(&mut self) {
        self.screen.get_or_insert_default();
    }

    /// Render every scanline of the current frame immediately without advancing
    /// CPU, MFP, or sound state (used when a short program exits before the
    /// raster beam finishes scanning the frame).
    pub fn flush_screen(&mut self) {
        if self.screen.is_none() {
            return;
        }
        let lines = self.crtc.as_ref().map(|c| c.raster().lines).unwrap_or(0);
        for line in 0..lines {
            self.draw_line(line);
        }
    }

    /// The same without what is left of earlier frames where nothing is drawn now, so
    /// that two machines in the same state have the same picture from here on.
    pub fn renew_screen(&mut self) {
        if let Some(screen) = &mut self.screen {
            *screen = Default::default();
        }
        self.flush_screen();
    }

    /// The frame as far as it is drawn, or `None` without [`Self::show_screen`].
    /// When Olivia or Sylvia drew over the last whole frame, it is that frame.
    pub fn picture(&mut self) -> Option<Picture> {
        if let Some(finished) = &self.finished {
            return Some(finished.clone());
        }
        self.picture_as_drawn()
    }

    fn picture_as_drawn(&mut self) -> Option<Picture> {
        Some(self.screen.as_mut()?.picture(self.crtc.as_ref()?))
    }

    /// Write down what is done to the sound chips from now on, and first how
    /// they are. Who calls this takes it away with [`Self::take_sound`].
    pub fn listen(&mut self) {
        self.heard = Some(Vec::new());
        let opm = self.opm.iter().flat_map(sound::Opm::changes);
        let adpcm = self.adpcm.iter().flat_map(sound::Adpcm::changes);
        let told = self.midi.iter().flat_map(|midi| midi.instrument.told());
        let told = told.map(SoundChange::Midi);
        let opn = self.mercury.iter().flat_map(mercury::Mercury::changes);
        let opn = opn.map(|register| SoundChange::Opn(register.at, register.value));
        let changes: Vec<_> = opm.chain(adpcm).chain(opn).chain(told).collect();
        for change in changes {
            self.hear(change);
        }
        if let Some(ppi) = &self.ppi {
            self.hear(SoundChange::Silent(ppi.port_c() & 3));
        }
    }

    pub fn stop_listening(&mut self) {
        self.heard = None;
    }

    /// What was written down since the last time, in the order of time.
    pub fn take_sound(&mut self) -> Vec<SoundEvent> {
        self.heard.as_mut().map(std::mem::take).unwrap_or_default()
    }

    fn hear(&mut self, change: SoundChange) {
        let at = self.elapsed;
        if let Some(heard) = self.heard.as_mut() {
            heard.push(SoundEvent { at, change });
        }
    }

    /// Nobody holds a key, a button or a stick any more.
    pub fn let_go(&mut self) {
        for key in 0..0x80 {
            if self.keys_down & 1 << key != 0 {
                self.send_key(key | 0x80);
            }
        }
        self.press_mouse(0);
        self.joysticks.release_all();
    }

    /// What is held now: a bit for each key that is down, the switches of both
    /// joysticks as [`Self::hold_joystick`] takes them, and the mouse buttons.
    #[must_use]
    pub fn held(&self) -> (u128, [u8; 2], u8) {
        let sticks = [0, 1].map(|port| !self.joysticks.read(port));
        let buttons = self.scc.as_ref().map_or(0, scc::Scc::buttons);
        (self.keys_down, sticks, buttons)
    }

    /// Be as a machine with the same ROMs and as much memory was that
    /// [`Keep::store`] has written. That leaves out the ROMs, and the picture
    /// and the sound, which are made from the state. After an error this
    /// machine is of no use any more.
    pub fn take_back(&mut self, from: &mut Source) -> Result<(), Broken> {
        let lengths = |bus: &Self| {
            [&bus.tvram, &bus.sram, &bus.video, &bus.sprite]
                .map(|memory| memory.as_ref().map(Vec::len))
        };
        let before = (self.ram.len(), lengths(self));
        self.restore(from)?;
        let clock = 10..=100;
        let has_clock = clock.contains(&self.clock_mhz)
            && (0..i64::from(self.clock_mhz)).contains(&self.clock_rem);
        if before != (self.ram.len(), lengths(self)) || !has_clock || !self.pace.is_sound() {
            return Err(Broken);
        }
        Ok(())
    }

    /// Whether two machines have the same ROMs.
    pub fn sum_of_roms(&self) -> u64 {
        let mut parts: Vec<&[u8]> = [&self.cgrom, &self.ipl]
            .map(|rom| rom.as_deref().unwrap_or_default())
            .to_vec();
        parts.extend(self.own_roms.iter().map(|(_, bytes)| &bytes[..]));
        sum(&parts)
    }

    /// Map graphic VRAM at `$C00000`.
    pub fn map_gvram(&mut self) {
        if self.gvram.is_none() {
            self.gvram = Some(gvram::Gvram::new());
        }
    }

    fn graphic_view(&self) -> gvram::View {
        self.crtc
            .as_ref()
            .map_or(gvram::View::Nibbles, crtc::Crtc::graphic_view)
    }

    /// Map the YM2151 page at `$E90000`.
    pub fn map_opm(&mut self) {
        self.opm.get_or_insert_with(sound::Opm::new);
    }

    /// Map the MIDI board at `$EAFA00`.
    pub fn map_midi(&mut self) {
        self.midi.get_or_insert_with(midi::Midi::default);
    }

    /// Map the area set at `$E86000` and the system port at `$E8E000`. A second
    /// call keeps the registers, as with everything below.
    pub fn map_area(&mut self) {
        self.area.get_or_insert(0);
        self.system.get_or_insert_default();
    }

    /// The first address that a program without privileges can use.
    pub fn supervisor_limit(&self) -> u32 {
        self.area.map_or(0, |last| (u32::from(last) + 1) << 13)
    }

    /// Map the I/O controller at `$E9C000`.
    pub fn map_ioc(&mut self) {
        self.ioc.get_or_insert_default();
    }

    /// The vector of the floppy controller. The three after it are for the
    /// drives, the hard disk and the printer.
    pub fn ioc_vector(&self) -> u8 {
        self.ioc.as_ref().map_or(0, ioc::Ioc::vector)
    }

    /// Map the 8255 at `$E9A000`.
    pub fn map_pia(&mut self) {
        self.ppi.get_or_insert_default();
        self.join_adpcm();
    }

    /// Map the video controller and the palettes at `$E82000`.
    pub fn map_video(&mut self) {
        self.video.get_or_insert_with(|| vec![0; bus::VIDEO_LEN]);
    }

    /// Map the sprites, the backgrounds and their patterns at `$EB0000`.
    pub fn map_graphic(&mut self) {
        self.sprite.get_or_insert_with(|| vec![0; bus::SPRITE_LEN]);
    }

    /// Map Sylvia, the sprite engine of X68030 Serenity, at `$EB7000`. It is
    /// no part of an X68000 or an X68030; programs written for it use it.
    pub fn map_sylvia(&mut self) {
        self.sylvia.get_or_insert_with(sylvia::Sylvia::new);
    }

    /// Map Olivia, the 3D engine of X68030 Serenity, at `$EB5000`.
    pub fn map_olivia(&mut self) {
        self.olivia.get_or_insert_with(olivia::Olivia::new);
    }

    /// Whether Sylvia and Olivia are there.
    pub fn engines(&self) -> (bool, bool) {
        (self.sylvia.is_some(), self.olivia.is_some())
    }

    /// The beam has finished a frame: Olivia and then Sylvia draw over it.
    fn end_engine_frame(&mut self) {
        if self.sylvia.is_none() && self.olivia.is_none() {
            return;
        }
        let base = self.picture_as_drawn();
        let mut picture = base.unwrap_or_else(|| {
            let (width, height) = self.crtc.as_ref().map_or((0, 0), |crtc| crtc.size());
            Picture {
                width,
                height,
                pixels: vec![0; width * height],
            }
        });
        let (width, height) = (picture.width, picture.height);
        let mut drew = false;
        if let Some(olivia) = &mut self.olivia {
            drew |= olivia.end_frame(&mut picture.pixels, width, height);
        }
        if let Some(sylvia) = &mut self.sylvia {
            sylvia.end_frame();
            if sylvia.shows() {
                sylvia.paint(&mut picture.pixels, width, height);
                drew = true;
            }
        }
        self.finished = (drew && self.screen.is_some()).then_some(picture);
    }

    /// Map the printer port at `$E8C000`. No printer is connected.
    pub fn map_printer(&mut self) {
        self.has_printer_port = true;
    }

    /// Map the MSM6258 at `$E92000`.
    pub fn map_adpcm(&mut self) {
        self.adpcm.get_or_insert_default();
        self.join_adpcm();
    }

    /// Port C of the 8255 sets the speed of the MSM6258.
    fn join_adpcm(&mut self) {
        if let (Some(ppi), Some(adpcm)) = (&self.ppi, &mut self.adpcm) {
            adpcm.set_port(ppi.port_c());
        }
    }

    /// Map the hard disk port at `$E96000`. No disk is connected.
    pub fn map_sasi(&mut self) {
        self.has_sasi = true;
    }

    /// Map the places of a SCSI board at `$EA0000` and of the registers of other
    /// boards from `$EAE000`. All are empty.
    pub fn map_scsi(&mut self) {
        self.has_scsi = true;
    }

    /// Map the place between the two ROMs, `$FC0000`–`$FDFFFF`.
    pub fn map_rom_gap(&mut self) {
        self.has_rom_gap = true;
    }

    pub fn tvram_mut(&mut self) -> Option<&mut [u8]> {
        self.tvram.as_deref_mut()
    }

    /// Map a 786432-byte image at [`CGROM_BASE`]. A later call replaces it.
    pub fn install_cgrom(&mut self, bytes: Vec<u8>) -> Result<(), CgromInstallError> {
        if bytes.len() != CGROM_LEN as usize {
            return Err(CgromInstallError);
        }
        self.cgrom = Some(bytes);
        Ok(())
    }

    /// A small ROM of the host's own inside the window of the IPL, for a
    /// machine that does not start from one. The rest of the window stays a
    /// bus error, and address 0 stays RAM.
    pub fn install_own_rom(&mut self, at: u32, bytes: Vec<u8>) -> Result<(), IplInstallError> {
        let end = at.checked_add(bytes.len() as u32).ok_or(IplInstallError)?;
        if at < IPL_BASE || end > IPL_BASE + IPL_LEN {
            return Err(IplInstallError);
        }
        self.own_roms.push((at, bytes));
        Ok(())
    }

    /// Map a 131072-byte image at [`IPL_BASE`] and arm the reset overlay.
    /// A later call replaces the image and arms the overlay again.
    pub fn install_ipl(&mut self, bytes: Vec<u8>) -> Result<(), IplInstallError> {
        if bytes.len() != IPL_LEN as usize {
            return Err(IplInstallError);
        }
        self.ipl = Some(bytes);
        self.reset_overlay = true;
        Ok(())
    }
}

keep!(RamBus {
    ram, tvram, sram, reset_overlay,
    rtc, keys_down, joysticks, dmac, fdc, elapsed, frames, mfp, scc,
    crtc, gvram, opm, adpcm,
    midi, area, system, ppi, ioc, video, sprite, sylvia, olivia, mercury,
    mercury_asks,
    has_printer_port, has_sasi, has_scsi, has_rom_gap, adpcm_asks, dma_works, pace,
    first_fault, deliver_interrupts, clock_mhz, clock_rem, owed_wait40,
} but {
    mask, cgrom, ipl, own_roms, screen, heard, cpu_model, finished,
    // How the host runs the bus.
    bus_waits,
    // What a debugger looks for, which is no part of the machine.
    watch,
    // The local memory of a 060turbo board: the state keeps it apart, only
    // where there is one, so that the states of other machines stay as they
    // were.
    local,
});

#[cfg(test)]
mod tests {
    use super::*;

    fn small() -> RamBus {
        RamBus::new(0x1_0000, AddressMask::MC68000)
    }

    #[test]
    fn word_is_big_endian() {
        let mut bus = small();
        bus.write_word(GuestAddr(0x1000), 0xABCD).unwrap();
        assert_eq!(bus.read_byte(GuestAddr(0x1000)).unwrap(), 0xAB);
        assert_eq!(bus.read_byte(GuestAddr(0x1001)).unwrap(), 0xCD);
        assert_eq!(bus.read_word(GuestAddr(0x1000)).unwrap(), 0xABCD);
    }

    #[test]
    fn tagged_pointer_uses_the_low_24_bits() {
        let mut bus = small();
        bus.write_word(GuestAddr(0x0300_1000), 0x1234).unwrap();
        assert_eq!(bus.read_word(GuestAddr(0x1000)).unwrap(), 0x1234);
        assert_eq!(bus.read_word(GuestAddr(0xFF00_1000)).unwrap(), 0x1234);
    }

    #[test]
    fn address_past_ram_is_a_bus_error_not_a_size_wrap() {
        let mut bus = small();
        bus.write_byte(GuestAddr(0), 0x5A).unwrap();
        // 64 KiB modulo would alias this to address 0. The 24-bit mask does not.
        assert_eq!(
            bus.read_byte(GuestAddr(0x0001_0000)),
            Err(BusError {
                address: GuestAddr(0x0001_0000)
            })
        );
        // Bit 24 is not an address line, so this is physical 0.
        assert_eq!(bus.read_byte(GuestAddr(0x0100_0000)).unwrap(), 0x5A);
    }

    #[test]
    fn access_that_crosses_the_end_of_ram_does_not_write() {
        let mut bus = small();
        let err = bus.write_word(GuestAddr(0xFFFF), 0xABCD).unwrap_err();
        assert_eq!(err.address, GuestAddr(0xFFFF));
        assert_eq!(bus.read_byte(GuestAddr(0xFFFF)).unwrap(), 0);
    }

    #[test]
    fn text_vram_is_writable_and_stops_at_its_end() {
        let mut bus = RamBus::xvi();
        bus.write_byte(GuestAddr(TVRAM_BASE), 0x5A).unwrap();
        assert_eq!(bus.read_byte(GuestAddr(TVRAM_BASE)).unwrap(), 0x5A);
        assert_eq!(bus.read_byte(GuestAddr(0x1000)).unwrap(), 0);
        let last = TVRAM_BASE + TVRAM_LEN - 1;
        assert_eq!(
            bus.write_word(GuestAddr(last), 0xABCD),
            Err(BusError {
                address: GuestAddr(last)
            })
        );
        assert_eq!(bus.read_byte(GuestAddr(last)).unwrap(), 0);
        let mut bare = small();
        assert_eq!(
            bare.read_byte(GuestAddr(TVRAM_BASE)),
            Err(BusError {
                address: GuestAddr(TVRAM_BASE)
            })
        );
    }

    #[test]
    fn cgrom_is_absent_until_installed() {
        let mut bus = RamBus::xvi();
        assert!(!bus.has_cgrom());
        assert_eq!(
            bus.read_byte(GuestAddr(CGROM_BASE)),
            Err(BusError {
                address: GuestAddr(CGROM_BASE)
            })
        );
    }

    #[test]
    fn installed_cgrom_is_readable_and_not_ram() {
        let mut bus = RamBus::xvi();
        let mut image = vec![0; CGROM_LEN as usize];
        image[0] = 0xA5;
        let glyph = (0x3_A800 + 0x41 * 16) as usize;
        image[glyph] = 0x3C;
        bus.install_cgrom(image).unwrap();
        assert!(bus.has_cgrom());
        assert_eq!(bus.read_byte(GuestAddr(CGROM_BASE)).unwrap(), 0xA5);
        assert_eq!(bus.read_byte(GuestAddr(0x00F3_AC10)).unwrap(), 0x3C);
        assert_eq!(bus.read_byte(GuestAddr(0x00FF_F3AC10)).unwrap(), 0x3C);
        bus.write_byte(GuestAddr(0x1000), 0x11).unwrap();
        assert_eq!(bus.read_byte(GuestAddr(0xFF00_1000)).unwrap(), 0x11);
        assert_eq!(
            bus.write_byte(GuestAddr(CGROM_BASE), 0),
            Err(BusError {
                address: GuestAddr(CGROM_BASE)
            })
        );
        assert_eq!(bus.read_byte(GuestAddr(CGROM_BASE)).unwrap(), 0xA5);
    }

    #[test]
    fn a_read_that_crosses_the_end_of_cgrom_fails() {
        let mut bus = RamBus::xvi();
        bus.install_cgrom(vec![0x5A; CGROM_LEN as usize]).unwrap();
        let last = CGROM_BASE + CGROM_LEN - 1;
        assert_eq!(bus.read_byte(GuestAddr(last)).unwrap(), 0x5A);
        assert_eq!(
            bus.read_word(GuestAddr(last)),
            Err(BusError {
                address: GuestAddr(last)
            })
        );
        assert_eq!(bus.read_byte(GuestAddr(last)).unwrap(), 0x5A);
    }

    #[test]
    fn a_short_image_is_rejected() {
        let mut bus = RamBus::xvi();
        assert_eq!(bus.install_cgrom(vec![0; 16]), Err(CgromInstallError));
        assert!(!bus.has_cgrom());
    }

    fn ipl_image(at: usize, bytes: &[u8]) -> Vec<u8> {
        let mut image = vec![0; IPL_LEN as usize];
        image[at..at + bytes.len()].copy_from_slice(bytes);
        image
    }

    #[test]
    fn a_rom_of_the_hosts_own_is_only_as_large_as_it_is() {
        let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
        assert!(bus.install_own_rom(IPL_BASE - 2, vec![0; 4]).is_err());
        assert!(bus
            .install_own_rom(IPL_BASE + IPL_LEN - 2, vec![0; 4])
            .is_err());
        bus.install_own_rom(0x00FF_1000, vec![1, 2, 3, 4]).unwrap();
        assert_eq!(bus.read_long(GuestAddr(0x00FF_1000)), Ok(0x0102_0304));
        assert_eq!(bus.read_word(GuestAddr(0)), Ok(0));
        for at in [IPL_BASE, 0x00FF_0FFE, 0x00FF_1004] {
            assert!(bus.read_word(GuestAddr(at)).is_err(), "{at:X}");
        }
        assert!(bus.write_word(GuestAddr(0x00FF_1000), 0).is_err());
    }

    #[test]
    fn ipl_is_absent_until_installed() {
        let mut bus = RamBus::xvi();
        assert!(!bus.has_ipl());
        assert!(!bus.reset_overlay());
        assert_eq!(
            bus.read_byte(GuestAddr(IPL_BASE)),
            Err(BusError {
                address: GuestAddr(IPL_BASE)
            })
        );
        assert_eq!(bus.install_ipl(vec![0; 16]), Err(IplInstallError));
        assert!(!bus.reset_overlay());
    }

    #[test]
    fn installed_ipl_is_readable_and_a_write_is_a_bus_error() {
        let mut bus = RamBus::xvi();
        bus.install_ipl(ipl_image(0, &[0xA5])).unwrap();
        assert!(bus.has_ipl());
        assert_eq!(bus.read_byte(GuestAddr(IPL_BASE)).unwrap(), 0xA5);
        assert_eq!(bus.read_byte(GuestAddr(0x01FE_0000)).unwrap(), 0xA5);
        assert_eq!(
            bus.write_byte(GuestAddr(IPL_BASE), 0),
            Err(BusError {
                address: GuestAddr(IPL_BASE)
            })
        );
        assert_eq!(bus.read_byte(GuestAddr(IPL_BASE)).unwrap(), 0xA5);
        let last = IPL_BASE + IPL_LEN - 1;
        assert_eq!(
            bus.read_word(GuestAddr(last)),
            Err(BusError {
                address: GuestAddr(last)
            })
        );
    }

    #[test]
    fn reset_overlay_reads_the_vector_until_ram_is_written() {
        let mut bus = RamBus::xvi();
        let vector = [0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88];
        bus.install_ipl(ipl_image(IPL_VECTOR_OFF, &vector)).unwrap();
        assert!(bus.reset_overlay());
        assert_eq!(bus.read_long(GuestAddr(0)).unwrap(), 0x1122_3344);
        assert_eq!(bus.read_long(GuestAddr(4)).unwrap(), 0x5566_7788);
        assert_eq!(bus.read_byte(GuestAddr(0)).unwrap(), 0x11);
        bus.write_byte(GuestAddr(0x1000), 1).unwrap();
        assert!(!bus.reset_overlay());
        assert_eq!(bus.read_long(GuestAddr(0)).unwrap(), 0);
        assert_eq!(bus.read_byte(GuestAddr(0)).unwrap(), 0);
    }

    #[test]
    fn a_long_that_starts_in_the_overlay_continues_into_ram() {
        let mut bus = RamBus::xvi();
        bus.install_ipl(ipl_image(IPL_VECTOR_OFF, &[1, 2, 3, 4, 5, 6, 7, 8]))
            .unwrap();
        bus.write_byte(GuestAddr(8), 0xAB).unwrap();
        bus.install_ipl(ipl_image(IPL_VECTOR_OFF, &[1, 2, 3, 4, 5, 6, 7, 8]))
            .unwrap();
        assert_eq!(bus.read_long(GuestAddr(6)).unwrap(), 0x0708_AB00);
    }

    #[test]
    fn a_060turbo_has_local_memory_at_10000000_and_others_do_not() {
        let mut bus = small();
        bus.fit(Hardware::from(CpuModel::Mc060Turbo));
        assert_eq!(bus.local_memory().map(<[u8]>::len), Some(16 << 20));
        bus.write_long(GuestAddr(0x1000_0000), 0x1234_5678).unwrap();
        bus.write_word(GuestAddr(0x10FF_FFFE), 0xABCD).unwrap();
        assert_eq!(bus.read_long(GuestAddr(0x1000_0000)).unwrap(), 0x1234_5678);
        // The board looks at 29 lines.
        assert_eq!(bus.read_long(GuestAddr(0x3000_0000)).unwrap(), 0x1234_5678);
        assert_eq!(bus.local_memory().unwrap()[0xFF_FFFE..], [0xAB, 0xCD]);
        // Nothing of it is in the X68030's memory, which is at $000000.
        assert_eq!(bus.read_long(GuestAddr(0)).unwrap(), 0);
        // What is past it goes to the X68030's bus, on 24 lines.
        bus.write_word(GuestAddr(0x1100_1000), 0x5A5A).unwrap();
        assert_eq!(bus.read_word(GuestAddr(0x1000)).unwrap(), 0x5A5A);

        let mut big = small();
        big.fit(Hardware {
            local_mib: 64,
            ..Hardware::from(CpuModel::Mc060Turbo)
        });
        assert_eq!(big.local_memory().map(<[u8]>::len), Some(64 << 20));

        for model in CpuModel::ALL {
            if model == CpuModel::Mc060Turbo {
                continue;
            }
            let mut other = small();
            other.fit(Hardware::from(model));
            assert!(other.local_memory().is_none(), "{model:?}");
            other.write_word(GuestAddr(0x1000_1000), 0x1357).unwrap();
            assert_eq!(other.read_word(GuestAddr(0x1000)).unwrap(), 0x1357);
        }
    }

    #[test]
    fn the_dma_controller_does_not_see_the_local_memory() {
        use dmac::DmaPort;
        let mut bus = small();
        bus.fit(Hardware::from(CpuModel::Mc060Turbo));
        bus.write_byte(GuestAddr(0x1000_0010), 0x77).unwrap();
        bus.write_byte(GuestAddr(0x10), 0x11).unwrap();
        assert_eq!(DmaPort::load(&mut bus, 0x1000_0010), Some(0x11));
        assert!(DmaPort::store(&mut bus, 0x1000_0020, &[0x22]));
        assert_eq!(bus.read_byte(GuestAddr(0x20)).unwrap(), 0x22);
        assert_eq!(bus.read_byte(GuestAddr(0x1000_0020)).unwrap(), 0);
    }
}
