//! Which device answers at an address, and what one byte does there.
//!
//! Written from the memory maps of "Inside X68000" and the technical data book.
//! What comes from where, and what they leave open, is in
//! `docs/device-sources.md`, under the fifth rewriting.

use crate::crtc::RasterCopy;
use crate::sound::SoundChange;
use crate::{
    dmac, gvram, mercury, mfp, scsi, BusError, RamBus, CGROM_BASE, CGROM_LEN, IPL_BASE,
    IPL_VECTOR_OFF, SRAM_BASE, SRAM_LEN, TVRAM_BASE, TVRAM_LEN, TVRAM_PLANE,
};
use xnr_types::GuestAddr;

const TVRAM_LAST: u32 = TVRAM_BASE + TVRAM_LEN - 1;
const SRAM_LAST: u32 = SRAM_BASE + SRAM_LEN - 1;
const CGROM_LAST: u32 = CGROM_BASE + CGROM_LEN - 1;
const GVRAM_LAST: u32 = gvram::GVRAM_END - 1;
const SCSI_LAST: u32 = scsi::BASE + scsi::LEN - 1;

/// `$E82000`–`$E827FF`: two palettes of 256 words and the registers.
pub const VIDEO_LEN: usize = 0x800;
const VIDEO_REGISTERS: usize = 0x400;
/// `$EB0000`–`$EB081F`, the registers for sprites and backgrounds.
const SPRITE_REGISTERS: u32 = 0x820;
/// `$EB8000`, the patterns and the maps, from here to the end of the page.
const PATTERNS: u32 = 0x8000;
pub const SPRITE_LEN: usize = (SPRITE_REGISTERS + PATTERNS) as usize;

/// What is read where nothing drives the lines of the bus.
const NOTHING: u8 = 0xFF;

/// The register of the YM2151 with two pins on it: what they are for.
const FM_PINS: u8 = 0x1B;
const SLOW_ADPCM: u8 = 0x80;
const FORCE_READY: u8 = 0x40;

/// Offset of the data direction register of the MFP.
const DIRECTION: u32 = 0x05;

/// Who answers. An access never goes from one to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    Ram,
    Graphic,
    Text,
    Crtc,
    Video,
    Dmac,
    Area,
    Mfp,
    Rtc,
    Printer,
    System,
    Opm,
    Adpcm,
    Fdc,
    Sasi,
    Scc,
    Ppi,
    Ioc,
    Scsi,
    Slots,
    Midi,
    Sylvia,
    Olivia,
    Mercury,
    Sprite,
    Sram,
    Cgrom,
    RomGap,
    Ipl,
}

impl Place {
    /// Registers come again in the first 256 bytes of a page, and the rest of
    /// it is empty. The I/O controller and the clock have the whole page. Only
    /// that of the I/O controller is in the documents: the rest is what the
    /// guest `gaps.x` had before.
    fn is_past_registers(self, address: u32) -> bool {
        let at = address & 0x1FFF;
        match self {
            Self::Mfp => at >= 0x40,
            Self::Dmac
            | Self::Area
            | Self::Printer
            | Self::System
            | Self::Opm
            | Self::Adpcm
            | Self::Fdc
            | Self::Sasi
            | Self::Scc
            | Self::Ppi => at >= 0x100,
            _ => false,
        }
    }

    fn reads_0(self) -> bool {
        matches!(
            self,
            Self::Dmac | Self::Mfp | Self::Opm | Self::Fdc | Self::Scc
        )
    }
}

/// The wait of one access of a 68000 at a physical address, in 1/40 of a
/// cycle: what XEiJ 0.26 charges at 10 MHz. The refresh of the DRAM costs
/// 1/8 of a cycle on every access below `$C00000`. The SRAM counts twice, as
/// in XEiJ. The sprite registers and the pattern area are what loops of word
/// accesses take there in XEiJ 0.26.10.08.
pub(crate) fn wait40(address: u32) -> u32 {
    match address {
        0..=0x00BF_FFFF => 5,
        0x00C0_0000..=0x00DF_FFFF => 44,
        0x00E0_0000..=0x00E7_FFFF => 80,
        0x00E8_0000..=0x00E8_1FFF => 40,
        0x00E8_2000..=0x00E8_23FF => 104,
        0x00E8_2400..=0x00E8_3FFF => 24,
        0x00E8_4000..=0x00E8_5FFF => 600,
        0x00E8_6000..=0x00E8_7FFF => 40,
        0x00E8_8000..=0x00E8_9FFF => 172,
        0x00E8_A000..=0x00E8_BFFF => 68,
        0x00E8_C000..=0x00E8_FFFF => 40,
        0x00E9_0000..=0x00E9_7FFF => 68,
        0x00E9_8000..=0x00E9_9FFF => 240,
        0x00E9_A000..=0x00E9_DFFF => 68,
        0x00EB_0000..=0x00EB_07FF => 150,
        0x00EB_8000..=0x00EB_FFFF => 125,
        0x00ED_0000..=0x00ED_3FFF => 80,
        _ => 40,
    }
}

impl RamBus {
    pub(crate) fn physical(&self, address: GuestAddr) -> u32 {
        address.on_bus(self.mask).0
    }

    /// `None` when nothing is there.
    fn place(&self, address: u32) -> Option<Place> {
        let (place, is_there) = match address {
            _ if address < self.ram_len() => (Place::Ram, true),
            gvram::GVRAM_BASE..=GVRAM_LAST => (Place::Graphic, self.gvram.is_some()),
            TVRAM_BASE..=TVRAM_LAST => (Place::Text, self.tvram.is_some()),
            // Every device has 8 KiB.
            0x00E8_0000..=0x00E9_FFFF => match address >> 13 & 0xF {
                0x0 => (Place::Crtc, self.crtc.is_some()),
                0x1 => (Place::Video, self.video.is_some()),
                0x2 => (Place::Dmac, self.dmac.is_some()),
                0x3 => (Place::Area, self.area.is_some()),
                0x4 => (Place::Mfp, self.mfp.is_some()),
                0x5 => (Place::Rtc, self.rtc.is_some()),
                0x6 => (Place::Printer, self.has_printer_port),
                0x7 => (Place::System, self.system.is_some()),
                0x8 => (Place::Opm, self.opm.is_some()),
                0x9 => (Place::Adpcm, self.adpcm.is_some()),
                0xA => (Place::Fdc, self.fdc.is_some()),
                0xB => (Place::Sasi, self.has_sasi),
                0xC => (Place::Scc, self.scc.is_some()),
                0xD => (Place::Ppi, self.ppi.is_some()),
                0xE => (Place::Ioc, self.ioc.is_some()),
                _ => return None,
            },
            0x00EA_FA00..=0x00EA_FA0F if self.midi.is_some() => (Place::Midi, true),
            scsi::BASE..=SCSI_LAST => (Place::Scsi, self.has_scsi),
            // Where the registers of boards are.
            0x00EA_E000..=0x00EA_FFFF => (Place::Slots, self.has_scsi),
            0x00EB_5000..=0x00EB_5FFF if self.olivia.is_some() => (Place::Olivia, true),
            0x00EB_7000..=0x00EB_7FFF if self.sylvia.is_some() => (Place::Sylvia, true),
            0x00EB_0000..=0x00EB_FFFF => (Place::Sprite, self.sprite.is_some()),
            mercury::BASE..=mercury::LAST => (Place::Mercury, self.mercury.is_some()),
            SRAM_BASE..=SRAM_LAST => (Place::Sram, self.sram.is_some()),
            CGROM_BASE..=CGROM_LAST => (Place::Cgrom, self.cgrom.is_some()),
            0x00FC_0000..=0x00FD_FFFF => (Place::RomGap, self.has_rom_gap),
            0x00FE_0000..=0x00FF_FFFF => (Place::Ipl, self.ipl_byte(address).is_some()),
            _ => return None,
        };
        is_there.then_some(place)
    }

    /// The one who answers for all `len` bytes.
    fn whole(&self, start: u32, len: u32) -> Result<Place, BusError> {
        self.place(start)
            .filter(|&place| (1..len).all(|index| self.place(start + index) == Some(place)))
            .ok_or(BusError {
                address: GuestAddr(start),
            })
    }

    /// The bytes of the local memory of a 060turbo board that an access of
    /// `len` bytes at `address` is, when it is wholly there. The board looks
    /// at 29 address lines; what is not its memory goes to the X68030's bus.
    fn in_local(&self, address: GuestAddr, len: usize) -> Option<std::ops::Range<usize>> {
        let local = self.local.as_ref()?;
        let offset = (address.0 & xnr_types::LOCAL_MEMORY_LINES)
            .checked_sub(xnr_types::LOCAL_MEMORY_BASE)? as usize;
        (offset + len <= local.len()).then_some(offset..offset + len)
    }

    /// The bytes of an access that begins there, when it is wholly in RAM.
    fn in_ram(&self, start: u32, len: usize) -> Option<std::ops::Range<usize>> {
        let start = start as usize;
        (start + len <= self.ram.len()).then_some(start..start + len)
    }

    /// The bytes of an access wholly in RAM, as a read sees them (the
    /// vectors of the IPL lie over the first 8 bytes after a reset).
    fn ram_bytes<const N: usize>(&self, start: u32) -> Option<[u8; N]> {
        let range = self.in_ram(start, N)?;
        let mut bytes = [0; N];
        bytes.copy_from_slice(&self.ram[range]);
        // Only the first 8 bytes can be covered, so most reads skip the look.
        if self.reset_overlay && start < 8 {
            for (index, byte) in (start..).zip(&mut bytes) {
                if let Some(vector) = self.overlay_byte(index) {
                    *byte = vector;
                }
            }
        }
        Some(bytes)
    }

    /// The word a read would give there, when it is wholly in RAM. A read of
    /// RAM changes nothing, so the CPU can look at an opcode with this and not
    /// read it twice.
    pub fn ram_word(&self, address: GuestAddr) -> Option<u16> {
        if let Some(range) = self.in_local(address, 2) {
            let local = self.local.as_ref()?;
            return Some(u16::from_be_bytes([
                local[range.start],
                local[range.start + 1],
            ]));
        }
        self.ram_bytes(self.physical(address))
            .map(u16::from_be_bytes)
    }

    fn read<const N: usize>(&mut self, address: GuestAddr) -> Result<[u8; N], BusError> {
        if let (Some(range), Some(local)) = (self.in_local(address, N), self.local.as_ref()) {
            let mut bytes = [0; N];
            bytes.copy_from_slice(&local[range]);
            return Ok(bytes);
        }
        let start = self.physical(address);
        if let Some(bytes) = self.ram_bytes(start) {
            return Ok(bytes);
        }
        let mut bytes = [0; N];
        let place = self.whole(start, N as u32)?;
        for (index, byte) in (start..).zip(&mut bytes) {
            *byte = self.read_at(place, index);
        }
        Ok(bytes)
    }

    pub fn read_byte(&mut self, address: GuestAddr) -> Result<u8, BusError> {
        self.read(address).map(u8::from_be_bytes)
    }

    pub fn read_word(&mut self, address: GuestAddr) -> Result<u16, BusError> {
        self.read(address).map(u16::from_be_bytes)
    }

    pub fn read_long(&mut self, address: GuestAddr) -> Result<u32, BusError> {
        self.read(address).map(u32::from_be_bytes)
    }

    pub fn write_byte(&mut self, address: GuestAddr, value: u8) -> Result<(), BusError> {
        self.write_bytes(address, &[value])
    }

    pub fn write_word(&mut self, address: GuestAddr, value: u16) -> Result<(), BusError> {
        self.write_bytes(address, &value.to_be_bytes())
    }

    pub fn write_long(&mut self, address: GuestAddr, value: u32) -> Result<(), BusError> {
        self.write_bytes(address, &value.to_be_bytes())
    }

    /// Nothing is written when not every byte has a place.
    fn write_bytes(&mut self, address: GuestAddr, bytes: &[u8]) -> Result<(), BusError> {
        if let Some(range) = self.in_local(address, bytes.len()) {
            if let Some(local) = self.local.as_mut() {
                local[range].copy_from_slice(bytes);
            }
            return Ok(());
        }
        let start = self.physical(address);
        if let Some(range) = self.in_ram(start, bytes.len()) {
            self.ram[range].copy_from_slice(bytes);
            self.reset_overlay = false;
            return Ok(());
        }
        let place = self.whole(start, bytes.len() as u32)?;
        if matches!(place, Place::Cgrom | Place::RomGap | Place::Ipl) {
            return Err(BusError {
                address: GuestAddr(start),
            });
        }
        for (index, &byte) in (start..).zip(bytes) {
            self.write_at(place, index, byte);
        }
        // The data lines carry a lone byte twice, and here both halves take it.
        if let ([byte], true) = (bytes, place == Place::Sprite && takes_words(start)) {
            self.write_at(place, start ^ 1, *byte);
        }
        Ok(())
    }

    /// Reset vector byte, or `None` when this address is ordinary RAM.
    fn overlay_byte(&self, address: u32) -> Option<u8> {
        if !self.reset_overlay || address >= 8 {
            return None;
        }
        self.ipl
            .as_ref()
            .map(|image| image[IPL_VECTOR_OFF + address as usize])
    }

    /// From the IPL, or from the host's own ROMs in its place.
    fn ipl_byte(&self, address: u32) -> Option<u8> {
        if let Some(image) = &self.ipl {
            return image.get((address - IPL_BASE) as usize).copied();
        }
        self.own_roms.iter().find_map(|(at, bytes)| {
            let from = address.checked_sub(*at)?;
            bytes.get(from as usize).copied()
        })
    }

    fn read_at(&mut self, place: Place, address: u32) -> u8 {
        self.read_of(place, address).unwrap_or(NOTHING)
    }

    /// `None` where nothing drives the lines.
    fn read_of(&mut self, place: Place, address: u32) -> Option<u8> {
        if place.is_past_registers(address) {
            return place.reads_0().then_some(0);
        }
        let within = |memory: &Option<Vec<u8>>, base: u32| {
            memory.as_ref()?.get((address - base) as usize).copied()
        };
        Some(match place {
            Place::Ram => return self.ram.get(address as usize).copied(),
            Place::Text => return within(&self.tvram, TVRAM_BASE),
            Place::Sram => return within(&self.sram, SRAM_BASE),
            Place::Cgrom => return within(&self.cgrom, CGROM_BASE),
            Place::Ipl => return self.ipl_byte(address),
            Place::Graphic => self.gvram.as_ref()?.read(self.graphic_view(), address),
            Place::Crtc => self.crtc.as_ref()?.read(address),
            Place::Video => *self.video.as_ref()?.get(video_cell(address)?)?,
            Place::Sprite => *self.sprite.as_ref()?.get(sprite_cell(address)?)?,
            Place::Sylvia => self.sylvia.as_ref()?.read(address - 0x00EB_7000),
            Place::Olivia => self.olivia.as_ref()?.read(address - 0x00EB_5000),
            Place::Mercury => {
                self.settle();
                self.mercury.as_mut()?.read(address)
            }
            Place::Dmac => {
                let value = self.dmac.as_ref()?.read(address);
                // The sampling clock of the Mercury Unit is on the PCL line of
                // channel 2, which shows in bit 0 of its status.
                let pcl = address & 0xFF == 0x80
                    && self
                        .mercury
                        .as_ref()
                        .is_some_and(|unit| unit.clock_line(self.elapsed));
                value | u8::from(pcl)
            }
            Place::Mfp => {
                self.settle();
                self.read_mfp(address)?
            }
            Place::Rtc => {
                self.settle();
                self.rtc.as_ref()?.read(address)
            }
            Place::System => {
                let is_fast = self.clock_mhz > 10;
                self.system.as_ref()?.read(address, is_fast)
            }
            Place::Opm => {
                self.settle();
                if address & 3 != 3 {
                    return None;
                }
                self.opm.as_ref()?.status()
            }
            Place::Adpcm if address & 3 == 1 => self.adpcm.as_ref()?.status(),
            Place::Fdc => {
                self.fdc_is_touched(address);
                let value = self.fdc.as_mut()?.read(address);
                self.hear_fdc();
                value
            }
            // No disk answers: all the signals are at rest.
            Place::Sasi if matches!(address & 7, 1 | 3) => 0,
            Place::Slots => 0,
            Place::Scc => self.scc.as_mut()?.read(address),
            Place::Ppi => self.ppi.as_ref()?.read(address, &self.joysticks),
            Place::Ioc => self.ioc.as_ref()?.read(address),
            Place::Scsi => scsi::read(address),
            Place::Midi => self.midi.as_mut()?.read(address),
            Place::Area | Place::Printer | Place::Adpcm | Place::Sasi | Place::RomGap => {
                return None;
            }
        })
    }

    /// The pins that the CRTC drives are read where the beam is now.
    fn read_mfp(&mut self, address: u32) -> Option<u8> {
        let mfp = self.mfp.as_mut()?;
        let value = mfp.read(address);
        let Some(crtc) = self.crtc.as_ref().filter(|_| mfp::is_gpip(address)) else {
            return Some(value);
        };
        let out = mfp.read(DIRECTION);
        let lines = crtc.sync_pins(self.pace.beam()) | mfp::GPIP_FIXED;
        Some(value & out | lines & !out)
    }

    fn write_at(&mut self, place: Place, address: u32, value: u8) {
        if place.is_past_registers(address) {
            return;
        }
        match place {
            Place::Graphic => {
                let view = self.graphic_view();
                if let Some(gvram) = &mut self.gvram {
                    gvram.write(view, address, value);
                }
            }
            Place::Text => self.write_text(address - TVRAM_BASE, value),
            Place::Sram => {
                let is_open = self
                    .system
                    .as_ref()
                    .is_some_and(|system| system.sram_is_open());
                if let Some(sram) = self.sram.as_mut().filter(|_| is_open) {
                    sram[(address - SRAM_BASE) as usize] = value;
                }
            }
            Place::Crtc => {
                let copy = self
                    .crtc
                    .as_mut()
                    .and_then(|crtc| crtc.write(address, value));
                if let Some(copy) = copy {
                    self.copy_raster(copy);
                }
            }
            Place::Video => {
                if let (Some(video), Some(cell)) = (&mut self.video, video_cell(address)) {
                    video[cell] = value;
                }
            }
            Place::Sprite => {
                if let (Some(sprite), Some(cell)) = (&mut self.sprite, sprite_cell(address)) {
                    sprite[cell] = value;
                }
            }
            Place::Sylvia => {
                if let Some(sylvia) = &mut self.sylvia {
                    sylvia.write(address - 0x00EB_7000, value, &self.ram);
                }
            }
            Place::Olivia => {
                let now_us = self.elapsed / 10;
                if let Some(olivia) = &mut self.olivia {
                    let mut memory = crate::olivia::Memory {
                        ram: &mut self.ram,
                        now_us,
                    };
                    olivia.write(address - 0x00EB_5000, value, &mut memory);
                }
            }
            Place::Mercury => {
                self.settle();
                let now = self.elapsed;
                let register = self
                    .mercury
                    .as_mut()
                    .and_then(|mercury| mercury.write(address, value, now));
                if let Some(register) = register {
                    self.hear(SoundChange::Opn(register.at, register.value));
                }
            }
            Place::Dmac => {
                self.with_dmac(|dmac, bus| dmac.write(address, value, bus));
            }
            Place::Area => {
                if let Some(area) = self.area.as_mut().filter(|_| address & 1 != 0) {
                    *area = value;
                }
            }
            Place::Mfp => {
                self.settle();
                if let Some(mfp) = &mut self.mfp {
                    mfp.write(address, value);
                }
            }
            Place::Rtc => {
                self.settle();
                if let Some(rtc) = &mut self.rtc {
                    rtc.write(address, value);
                }
            }
            Place::System => {
                if let Some(system) = &mut self.system {
                    system.write(address, value);
                    // HRL at $E8E007 bit 1 chooses the dot clock, and so the
                    // length of a line.
                    if address & 0xF == 0x7 {
                        if let Some(crtc) = &mut self.crtc {
                            crtc.set_hrl(value & 0x02 != 0);
                        }
                    }
                }
            }
            Place::Opm => self.write_opm(address, value),
            Place::Adpcm => self.write_adpcm(address, value),
            Place::Fdc => {
                self.fdc_is_touched(address);
                if let Some(fdc) = &mut self.fdc {
                    fdc.write(address, value);
                }
                self.hear_fdc();
            }
            Place::Scc => {
                if let Some(scc) = &mut self.scc {
                    scc.write(address, value);
                }
            }
            Place::Ppi => self.write_ppi(address, value),
            Place::Ioc => {
                if let Some(ioc) = &mut self.ioc {
                    ioc.write(address, value);
                }
            }
            Place::Midi => {
                if let Some(midi) = &mut self.midi {
                    midi.write(address, value);
                }
            }
            // RAM and ROM do not come here, and at the others nobody is.
            Place::Ram | Place::Cgrom | Place::RomGap | Place::Ipl => {}
            Place::Printer | Place::Sasi | Place::Scsi | Place::Slots => {}
        }
    }

    /// One byte of the text screen, in one plane or in all that are chosen.
    fn write_text(&mut self, at: u32, value: u8) {
        let Some(tvram) = &mut self.tvram else {
            return;
        };
        let (plane, offset) = (at / TVRAM_PLANE, (at % TVRAM_PLANE) as usize);
        let crtc = self.crtc.as_ref();
        let planes = crtc
            .and_then(|crtc| crtc.joined_planes())
            .unwrap_or(1 << plane);
        let kept = crtc.map_or(0, |crtc| crtc.protected_bits(offset));
        for (index, plane) in tvram
            .as_chunks_mut::<{ TVRAM_PLANE as usize }>()
            .0
            .iter_mut()
            .enumerate()
        {
            if planes >> index & 1 != 0 {
                plane[offset] = plane[offset] & kept | value & !kept;
            }
        }
    }

    fn copy_raster(&mut self, copy: RasterCopy) {
        let Some(tvram) = &mut self.tvram else {
            return;
        };
        for (index, plane) in tvram
            .as_chunks_mut::<{ TVRAM_PLANE as usize }>()
            .0
            .iter_mut()
            .enumerate()
        {
            if copy.planes >> index & 1 != 0 {
                plane.copy_within(copy.from..copy.from + crate::crtc::RASTER_BYTES, copy.to);
            }
        }
    }

    fn write_opm(&mut self, address: u32, value: u8) {
        self.settle();
        let Some(opm) = &mut self.opm else {
            return;
        };
        match address & 3 {
            1 => return opm.select(value),
            3 => {}
            _ => return,
        }
        let register = opm.write(value);
        self.hear(SoundChange::Fm(register, value));
        if register != FM_PINS {
            return;
        }
        if let Some(fdc) = &mut self.fdc {
            fdc.set_force_ready(value & FORCE_READY != 0);
        }
        self.change_adpcm(|adpcm| adpcm.set_slow(value & SLOW_ADPCM != 0));
    }

    /// Tells the listener when the speed is another one now, or whether it plays.
    fn change_adpcm(&mut self, change: impl FnOnce(&mut crate::sound::Adpcm)) {
        let Some(adpcm) = &mut self.adpcm else {
            return;
        };
        let before = adpcm.changes();
        change(adpcm);
        let after = adpcm.changes();
        for (before, after) in before.into_iter().zip(after) {
            if before != after {
                self.hear(after);
            }
        }
    }

    fn write_adpcm(&mut self, address: u32, value: u8) {
        match address & 3 {
            1 => self.change_adpcm(|adpcm| adpcm.command(value)),
            // A chip that stands has no use for them.
            3 if self.adpcm.as_ref().is_some_and(|adpcm| adpcm.is_playing()) => {
                self.hear(SoundChange::Samples(value));
            }
            _ => {}
        }
    }

    fn write_ppi(&mut self, address: u32, value: u8) {
        let Some(ppi) = &mut self.ppi else {
            return;
        };
        let before = ppi.port_c();
        ppi.write(address, value);
        let port_c = ppi.port_c();
        if before == port_c {
            return;
        }
        self.change_adpcm(|adpcm| adpcm.set_port(port_c));
        if (before ^ port_c) & 3 != 0 {
            self.hear(SoundChange::Silent(port_c & 3));
        }
    }

    /// The controller takes its interrupt back when its data register is used.
    fn fdc_is_touched(&mut self, address: u32) {
        if let Some(ioc) = self.ioc.as_mut().filter(|_| address & 7 == 3) {
            ioc.set_fdc(false);
        }
    }

    /// After an access of the DMA controller this waits until it is known whether
    /// that was the last one, since the floppy controller goes on when asked.
    pub(crate) fn hear_fdc(&mut self) {
        if self.dma_works {
            return;
        }
        let asks = self.fdc.as_mut().is_some_and(|fdc| fdc.take_interrupt());
        if let Some(ioc) = self.ioc.as_mut().filter(|_| asks) {
            ioc.set_fdc(true);
        }
    }
}

/// Where a byte of the video controller is kept. After the palettes each
/// register has 256 bytes, and the word comes again in all of them.
fn video_cell(address: u32) -> Option<usize> {
    match (address & 0x1FFF) as usize {
        at @ 0..VIDEO_REGISTERS => Some(at),
        at @ VIDEO_REGISTERS..VIDEO_LEN => Some(at & 0x701),
        _ => None,
    }
}

/// Where a byte of the sprite controller is kept.
fn sprite_cell(address: u32) -> Option<usize> {
    let at = address & 0xFFFF;
    match at {
        0..SPRITE_REGISTERS => Some(at as usize),
        PATTERNS.. => Some((at - PATTERNS + SPRITE_REGISTERS) as usize),
        _ => None,
    }
}

/// The sprites, the patterns and the maps, and not the registers after them.
fn takes_words(address: u32) -> bool {
    !(0x400..PATTERNS).contains(&(address & 0xFFFF))
}

/// The address lines of the DMA controller.
const DMA_LINES: u32 = 0x00FF_FFFF;

/// The bus as the DMA controller sees it. The controller itself is not on it
/// while it works. It drives 24 address lines, so the local memory of a
/// 060turbo board is not there for it.
impl dmac::DmaPort for RamBus {
    fn load(&mut self, address: u32) -> Option<u8> {
        self.read_byte(GuestAddr(address & DMA_LINES)).ok()
    }

    fn store(&mut self, address: u32, value: &[u8]) -> bool {
        self.write_bytes(GuestAddr(address & DMA_LINES), value)
            .is_ok()
    }

    fn requests(&self, channel: usize) -> bool {
        match channel {
            0 => self.fdc.as_ref().is_some_and(|fdc| fdc.wants_data()),
            2 => self.mercury_asks,
            3 => self.adpcm_asks,
            // There is no hard disk, and nothing in the slots.
            _ => false,
        }
    }
}
