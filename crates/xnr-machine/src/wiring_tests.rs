//! The devices together, as a program on the bus meets them.

use crate::sound::SoundChange;
use crate::*;

const SECOND: i32 = 10_000_000;

fn read(bus: &mut RamBus, at: u32) -> u8 {
    bus.read_byte(GuestAddr(at)).unwrap()
}

fn write(bus: &mut RamBus, at: u32, value: u8) {
    bus.write_byte(GuestAddr(at), value).unwrap();
}

fn word(bus: &mut RamBus, at: u32) -> u16 {
    bus.read_word(GuestAddr(at)).unwrap()
}

fn write_word(bus: &mut RamBus, at: u32, value: u16) {
    bus.write_word(GuestAddr(at), value).unwrap();
}

/// So that no other device is in the way.
fn with(map: impl FnOnce(&mut RamBus)) -> RamBus {
    let mut bus = RamBus::new(0x1_0000, AddressMask::MC68000);
    map(&mut bus);
    bus
}

fn answers(bus: &mut RamBus, at: u32) -> bool {
    let reads = bus.read_byte(GuestAddr(at)).is_ok();
    let whole = bus.read_long(GuestAddr(at));
    assert_eq!(reads, whole.is_ok(), "{at:X}");
    reads
}

#[test]
fn every_device_is_where_the_maps_say() {
    let mut bus = RamBus::xvi();
    let places = [
        (0x0000_0000, 0x0020_0000),
        (0x00C0_0000, 0x00E9_E000),
        (0x00EA_0000, 0x00EA_2000),
        (0x00EA_E000, 0x00EC_0000),
        (0x00ED_0000, 0x00ED_4000),
        (0x00FC_0000, 0x00FE_0000),
    ];
    for (first, end) in places {
        for at in (first..end).step_by(0x1000) {
            assert!(answers(&mut bus, at), "{at:X}");
        }
        assert!(answers(&mut bus, end - 4));
        for at in [end, end + 0x40] {
            let known = places.iter().any(|place| (place.0..place.1).contains(&at));
            assert_eq!(answers(&mut bus, at), known, "{at:X}");
            assert_eq!(bus.write_byte(GuestAddr(at), 0).is_ok(), known);
        }
    }
    for at in [0x00EA_2000, 0x00EA_DFFC, 0x00EC_0000, 0x00EE_0000] {
        assert!(!answers(&mut bus, at), "{at:X}");
    }
}

#[test]
fn a_device_is_there_only_when_it_is_mapped() {
    type Map = fn(&mut RamBus);
    let devices: [(u32, Map); 20] = [
        (0x00C0_0000, RamBus::map_gvram),
        (0x00E0_0000, RamBus::map_tvram),
        (0x00E8_0000, RamBus::map_crtc),
        (0x00E8_2000, RamBus::map_video),
        (0x00E8_4000, RamBus::map_dmac),
        (0x00E8_6000, RamBus::map_area),
        (0x00E8_8000, RamBus::map_mfp),
        (0x00E8_A000, RamBus::map_rtc),
        (0x00E8_C000, RamBus::map_printer),
        (0x00E9_0000, RamBus::map_opm),
        (0x00E9_2000, RamBus::map_adpcm),
        (0x00E9_4000, RamBus::map_fdc),
        (0x00E9_6000, RamBus::map_sasi),
        (0x00E9_8000, RamBus::map_scc),
        (0x00E9_A000, RamBus::map_pia),
        (0x00E9_C000, RamBus::map_ioc),
        (0x00EA_0000, RamBus::map_scsi),
        (0x00EA_FA00, RamBus::map_midi),
        (0x00EB_0000, RamBus::map_graphic),
        (0x00FC_0000, RamBus::map_rom_gap),
    ];
    for (base, map) in devices {
        let mut bus = with(map);
        for (other, _) in devices {
            // The MIDI board is in the place for all boards.
            let known = other == base || (base, other) == (0x00EA_0000, 0x00EA_FA00);
            assert_eq!(answers(&mut bus, other), known, "{base:X} {other:X}");
        }
        assert_eq!(answers(&mut bus, 0x00E8_E000), base == 0x00E8_6000);
        bus.advance_mfp(1_000_000);
        let asks = base == 0x00E8_8000;
        assert_eq!(bus.pending_interrupt(), asks.then_some(6), "{base:X}");
    }
}

#[test]
fn an_access_across_two_devices_does_nothing() {
    let mut bus = RamBus::xvi();
    for at in [0x001F_FFFE, 0x00E7_FFFE, 0x00E8_1FFE, 0x00E9_DFFE] {
        let fault = Err(BusError {
            address: GuestAddr(at),
        });
        let before = word(&mut bus, at);
        assert_eq!(bus.write_long(GuestAddr(at), 0x1234_5678), fault);
        assert_eq!(bus.read_long(GuestAddr(at)), fault.map(|()| 0));
        assert_eq!(word(&mut bus, at), before);
    }
    // From the video controller to the registers of the DMA controller.
    assert!(bus.write_long(GuestAddr(0x00E8_3FFE), 0xFFFF_FFFF).is_err());
    assert_eq!(read(&mut bus, 0x00E8_4000), 0);
    assert!(bus.write_word(GuestAddr(0x00FD_0000), 0).is_err());
    assert_eq!(word(&mut bus, 0x00FD_0000), 0xFFFF);
    assert!(bus.read_word(GuestAddr(0x00FF_FFFF)).is_err());
}

#[test]
fn second_mapping_keeps_the_state() {
    let mut bus = RamBus::xvi();
    write(&mut bus, 0x00E8_6001, 7);
    write(&mut bus, 0x00E8_E001, 3);
    write(&mut bus, 0x00E9_A005, 0x0B);
    write(&mut bus, 0x00E9_C003, 0x83);
    write_word(&mut bus, 0x00E8_2002, 0x1234);
    write_word(&mut bus, 0x00EB_8000, 0x5678);
    bus.map_area();
    bus.map_pia();
    bus.map_ioc();
    bus.map_video();
    bus.map_graphic();
    bus.map_adpcm();
    assert_eq!(bus.supervisor_limit(), 0x1_0000);
    assert_eq!(read(&mut bus, 0x00E8_E001) & 15, 3);
    assert_eq!(read(&mut bus, 0x00E9_A005), 0x0B);
    assert_eq!(bus.ioc_vector(), 0x80);
    assert_eq!(word(&mut bus, 0x00E8_2002), 0x1234);
    assert_eq!(word(&mut bus, 0x00EB_8000), 0x5678);
}

#[test]
fn the_area_goes_in_steps_of_8_kib() {
    let mut bus = RamBus::xvi();
    assert_eq!(bus.supervisor_limit(), 0x2000);
    write_word(&mut bus, 0x00E8_6000, 0xFF0F);
    assert_eq!(bus.supervisor_limit(), 0x2_0000);
    write(&mut bus, 0x00E8_6000, 3);
    assert_eq!(bus.supervisor_limit(), 0x2_0000);
    write(&mut bus, 0x00E8_6001, 0xFF);
    assert_eq!(bus.supervisor_limit(), 0x20_0000);
    assert_eq!(word(&mut bus, 0x00E8_6000), 0xFFFF);
    assert_eq!(with(|_| ()).supervisor_limit(), 0);
}

#[test]
fn the_sram_is_locked_until_the_port_opens_it() {
    let mut bus = RamBus::xvi();
    write_word(&mut bus, 0x00ED_0010, 0x1234);
    assert_eq!(word(&mut bus, 0x00ED_0010), 0xFFFF);
    write(&mut bus, 0x00E8_E00D, 0x31);
    write_word(&mut bus, 0x00ED_0010, 0x1234);
    write(&mut bus, 0x00E8_E00D, 0);
    write_word(&mut bus, 0x00ED_0010, 0x5678);
    assert_eq!(word(&mut bus, 0x00ED_0010), 0x1234);
}

#[test]
fn colours_and_patterns_keep_each_byte() {
    let mut bus = RamBus::xvi();
    for at in [0x00E8_2000, 0x00E8_2600, 0x00EB_0800, 0x00EB_0810] {
        write_word(&mut bus, at, 0x1234);
        assert_eq!(word(&mut bus, at), 0x1234, "{at:X}");
        write(&mut bus, at, 0x56);
        assert_eq!(word(&mut bus, at), 0x5634, "{at:X}");
        write(&mut bus, at + 1, 0x78);
        assert_eq!(word(&mut bus, at), 0x5678, "{at:X}");
    }
    for at in [0x00E8_2800, 0x00EB_0820, 0x00EB_7FFE] {
        write_word(&mut bus, at, 0x1234);
        assert_eq!(word(&mut bus, at), 0xFFFF, "{at:X}");
    }
}

#[test]
fn a_lone_byte_fills_a_word_of_sprites_and_patterns() {
    let mut bus = RamBus::xvi();
    for at in [0x00EB_0000, 0x00EB_03FE, 0x00EB_8000, 0x00EB_FFFE] {
        for half in [0, 1] {
            write_word(&mut bus, at, 0x1234);
            assert_eq!(word(&mut bus, at), 0x1234);
            write(&mut bus, at + half, 0x56);
            assert_eq!(word(&mut bus, at), 0x5656, "{at:X}");
        }
        let long = GuestAddr(at & !3);
        bus.write_long(long, 0x1234_5678).unwrap();
        assert_eq!(bus.read_long(long).unwrap(), 0x1234_5678);
    }
}

#[test]
fn registers_do_not_fill_their_page() {
    let mut bus = RamBus::xvi();
    write_word(&mut bus, 0x00E8_2500, 0x1234);
    assert_eq!(word(&mut bus, 0x00E8_25FE), 0x1234);
    // The last word of a long stays.
    bus.write_long(GuestAddr(0x00E8_2500), 0x1111_2222).unwrap();
    assert_eq!(word(&mut bus, 0x00E8_2500), 0x2222);
    assert_eq!(word(&mut bus, 0x00E8_2400), 0);
    write(&mut bus, 0x00E8_E101, 3);
    write(&mut bus, 0x00E9_A105, 3);
    assert_eq!(read(&mut bus, 0x00E8_E001), 0xFE);
    assert_eq!(read(&mut bus, 0x00E9_A005), 0x0B);
    for at in [
        0x00E8_4180,
        0x00E8_8041,
        0x00E9_4101,
        0x00E9_8105,
        0x00EA_E000,
        0x00EA_FC04,
    ] {
        assert_eq!(read(&mut bus, at), 0, "{at:X}");
    }
    for at in [0x00E8_E101, 0x00E9_A101, 0x00E8_2801] {
        assert_eq!(read(&mut bus, at), 0xFF, "{at:X}");
    }
    // The books have `E9C**1H` for this one.
    let first = read(&mut bus, 0x00E9_C001);
    write(&mut bus, 0x00E9_CF31, 5);
    assert_ne!(read(&mut bus, 0x00E9_C001), first);
    assert_eq!(read(&mut bus, 0x00E9_C001) & 0x0F, 5);
}

#[test]
fn text_goes_to_all_chosen_planes_and_past_the_mask() {
    let mut bus = RamBus::xvi();
    let planes = |bus: &mut RamBus| [0, 1, 2, 3].map(|n| word(bus, TVRAM_BASE + n * 0x2_0000));
    write_word(&mut bus, 0x00E8_002E, 0xF00F);
    write_word(&mut bus, 0x00E2_0000, 0xAAAA);
    assert_eq!(planes(&mut bus), [0, 0xAAAA, 0, 0]);
    // Planes 0 and 2, whichever the address says, without the mask.
    write_word(&mut bus, 0x00E8_002A, 0x0150);
    write_word(&mut bus, 0x00E6_0000, 0x1234);
    assert_eq!(planes(&mut bus), [0x1234, 0xAAAA, 0x1234, 0]);
    // With it. A 1 keeps a bit.
    write_word(&mut bus, 0x00E8_002A, 0x0330);
    write_word(&mut bus, 0x00E0_0000, 0x5555);
    assert_eq!(planes(&mut bus), [0x1554, 0xA55A, 0x1234, 0]);
    // The mask alone, and by bytes.
    write_word(&mut bus, 0x00E8_002A, 0x0200);
    write(&mut bus, 0x00E6_0000, 0xFF);
    write(&mut bus, 0x00E6_0001, 0xFF);
    assert_eq!(planes(&mut bus)[3], 0x0FF0);
    write_word(&mut bus, 0x00E8_002A, 0x0100);
    write_word(&mut bus, 0x00E0_0000, 0xFFFF);
    assert_eq!(planes(&mut bus), [0x1554, 0xA55A, 0x1234, 0x0FF0]);
}

#[test]
fn a_raster_copy_moves_four_lines_of_the_chosen_planes() {
    let mut bus = RamBus::xvi();
    for plane in 0..4 {
        for at in [0x400, 0x5FE] {
            write_word(&mut bus, TVRAM_BASE + plane * 0x2_0000 + at, 0x1111);
        }
    }
    write_word(&mut bus, 0x00E8_002A, 0x000A);
    write_word(&mut bus, 0x00E8_002C, 0x02FF);
    write_word(&mut bus, 0x00E8_0480, 8);
    for plane in 0..4 {
        let copied = if plane % 2 == 1 { 0x1111 } else { 0 };
        for at in [0x1_FE00, 0x1_FFFE] {
            let at = TVRAM_BASE + plane * 0x2_0000 + at;
            assert_eq!(word(&mut bus, at), copied);
        }
    }
}

#[test]
fn joysticks_come_through_the_8255() {
    let mut bus = RamBus::xvi();
    bus.hold_joystick(0, 0x41);
    bus.hold_joystick(1, 0x08);
    let sticks = |bus: &mut RamBus| (read(bus, 0x00E9_A001), read(bus, 0x00E9_A003));
    assert_eq!(sticks(&mut bus), (0xBE, 0xF7));
    write(&mut bus, 0x00E9_A005, 0x30);
    assert_eq!(sticks(&mut bus), (0xFF, 0xFF));
}

#[test]
fn time_is_the_same_at_any_clock() {
    for (mhz, chunk) in [(10, 4), (16, 7), (25, 13), (33, 101), (100, 1_000_001)] {
        let mut bus = RamBus::xvi();
        bus.set_clock_mhz(mhz);
        let mut left = mhz as i32 * 1_000_000;
        while left > 0 {
            bus.advance_mfp(left.min(chunk));
            left -= chunk;
        }
        assert_eq!(bus.elapsed(), SECOND as u64, "{mhz}");
        // 61.46 frames of the standard screen, and a second of the clock.
        assert_eq!(bus.frames(), 61, "{mhz}");
        assert_eq!(read(&mut bus, 0x00E8_A001) & 15, 1, "{mhz}");
        let before = bus.elapsed();
        bus.advance_mfp(0);
        bus.advance_mfp(-5);
        assert_eq!(bus.elapsed(), before);
    }
}

#[test]
fn a_slice_ends_when_a_device_has_its_turn() {
    for mhz in [10, 16, 33, 100] {
        let mut bus = RamBus::xvi();
        bus.set_clock_mhz(mhz);
        for _ in 0..5_000 {
            let left = bus.slice_left();
            assert!((1..=20 * mhz as i32).contains(&left));
            if left > 1 {
                let before = bus.elapsed();
                bus.advance_mfp(left - 1);
                assert!(bus.elapsed() - before < 200);
                assert_eq!(bus.slice_left(), 1);
            }
            bus.advance_mfp(1);
        }
        assert!(bus.elapsed() > 5_000 * 90);
    }
}

#[test]
fn the_beam_drives_the_pins() {
    let mut bus = RamBus::xvi();
    let mut shown = 0;
    let mut sync = 0;
    for _ in 0..16_270 {
        let pins = read(&mut bus, 0x00E8_8001);
        assert_eq!(pins & 0x2B, 0x2B);
        shown += u32::from(pins >> 4 & 1);
        sync += u32::from(pins >> 7);
        bus.advance_mfp(10);
    }
    // 240 of 260 lines, and 2 of 38 characters.
    assert!((14_900..15_150).contains(&shown), "{shown}");
    assert!((800..920).contains(&sync), "{sync}");
}

/// The MFP begins as Human68k leaves it, and asks at once.
fn quiet(bus: &mut RamBus) {
    write(bus, 0x00E8_8007, 0);
    write(bus, 0x00E8_8009, 0);
}

/// Timer C with 1/200 of its clock and 200 counts: 10 ms.
fn start_timer(bus: &mut RamBus) {
    quiet(bus);
    write(bus, 0x00E8_801D, 0);
    for (register, value) in [(0x09, 0x20), (0x15, 0x20), (0x17, 0x40), (0x23, 200)] {
        write(bus, 0x00E8_8000 + register, value);
    }
    write(bus, 0x00E8_801D, 0x70);
}

#[test]
fn a_timer_is_as_exact_as_a_slice() {
    let mut bus = RamBus::xvi();
    bus.advance_mfp(1_234);
    start_timer(&mut bus);
    bus.advance_mfp(99_999);
    assert_eq!(bus.pending_interrupt(), None);
    // A program sees the counter as it is, between two slices too.
    assert_eq!(read(&mut bus, 0x00E8_8023), 1);
    bus.advance_mfp(200);
    assert_eq!(bus.pending_interrupt(), Some(6));
    bus.set_interrupt_delivery(false);
    assert_eq!(bus.pending_interrupt(), None);
    bus.set_interrupt_delivery(true);
    assert_eq!(bus.acknowledge_interrupt(5), None);
    assert_eq!(bus.acknowledge_interrupt(6), Some(0x45));
    assert_eq!(bus.pending_interrupt(), None);
    assert_eq!(bus.acknowledge_interrupt(6), None);
}

#[test]
fn an_interrupt_takes_44_clocks_of_the_cpu() {
    let mut bus = RamBus::xvi();
    bus.note_interrupt_accept(0x45);
    assert_eq!(bus.elapsed(), 44);
    bus.set_clock_mhz(20);
    bus.note_interrupt_accept(25);
    assert_eq!(bus.elapsed(), 66);
}

/// A program for the floppy controller that gives a command byte by byte.
fn command(bus: &mut RamBus, bytes: &[u8]) {
    for &byte in bytes {
        assert_eq!(read(bus, 0x00E9_4001) & 0xC0, 0x80);
        write(bus, 0x00E9_4003, byte);
    }
}

fn disk() -> Vec<u8> {
    (0..1_261_568_u32)
        .map(|at| (at / 1024 * 7 + at) as u8)
        .collect()
}

/// A channel for an 8-bit device: external requests, one address stands.
fn channel(bus: &mut RamBus, at: u32, operation: u8, count: u16, memory: u32, device: u32) {
    write(bus, at + 0x04, 0x80);
    write(bus, at + 0x05, operation);
    write(bus, at + 0x06, 0x04);
    write_word(bus, at + 0x0A, count);
    bus.write_long(GuestAddr(at + 0x0C), memory).unwrap();
    bus.write_long(GuestAddr(at + 0x14), device).unwrap();
}

#[test]
fn a_disk_comes_by_dma_at_its_own_pace() {
    let mut bus = RamBus::xvi();
    quiet(&mut bus);
    bus.insert_xdf(disk());
    write(&mut bus, 0x00E9_C001, 4);
    write(&mut bus, 0x00E9_C003, 0x60);
    write(&mut bus, 0x00E9_4007, 0x80);
    command(&mut bus, &[0x03, 0xDF, 0x02]);
    command(&mut bus, &[0x07, 0]);
    assert_eq!(read(&mut bus, 0x00E9_C001), 0x84);
    assert_eq!(bus.pending_interrupt(), Some(1));
    assert_eq!(bus.acknowledge_interrupt(1), Some(0x60));
    assert_eq!(bus.pending_interrupt(), None);
    // SENSE INTERRUPT STATUS takes the interrupt back.
    command(&mut bus, &[0x08]);
    assert_eq!(read(&mut bus, 0x00E9_C001), 4);
    assert_eq!(read(&mut bus, 0x00E9_4003) & 0xF8, 0x20);
    read(&mut bus, 0x00E9_4003);

    channel(&mut bus, 0x00E8_4000, 0xB2, 2048, 0x1_0000, 0x00E9_4003);
    write(&mut bus, 0x00E8_4025, 0x64);
    write(&mut bus, 0x00E8_4007, 0x88);
    // Sector 3 and 4 of the first track.
    command(&mut bus, &[0x46, 0, 0, 0, 3, 3, 8, 0x35, 0xFF]);
    let began = bus.elapsed();
    while bus.pending_interrupt().is_none() {
        assert!(bus.elapsed() - began < 1_000_000);
        bus.advance_mfp(8);
    }
    let took = bus.elapsed() - began;
    assert!((2047 * 160..2049 * 160 + 400).contains(&took), "{took}");
    assert_eq!(&bus.ram()[0x1_0000..0x1_0800], &disk()[2048..4096]);
    assert_eq!(bus.dma_operands(), 2048);
    // The end of the DMA ended the command, and that comes second.
    assert_eq!(bus.acknowledge_interrupt(3), Some(0x64));
    write(&mut bus, 0x00E8_4000, 0xFF);
    assert_eq!(bus.pending_interrupt(), Some(1));
    let result = [0; 7].map(|_: u8| read(&mut bus, 0x00E9_4003));
    assert_eq!(result, [0, 0, 0, 0, 0, 5, 3]);
    assert_eq!(bus.pending_interrupt(), None);
}

fn changes(bus: &mut RamBus) -> Vec<SoundChange> {
    let events = bus.take_sound();
    assert!(events.windows(2).all(|two| two[0].at <= two[1].at));
    events.into_iter().map(|event| event.change).collect()
}

#[test]
fn samples_come_by_dma_as_the_chip_asks() {
    let mut bus = RamBus::xvi();
    bus.listen();
    assert_eq!(
        changes(&mut bus),
        [
            SoundChange::Rate(15_625),
            SoundChange::Playing(false),
            SoundChange::Silent(3)
        ]
    );
    for at in 0..100 {
        write(&mut bus, 0x8000 + at, at as u8);
    }
    write(&mut bus, 0x00E9_A005, 0x08);
    assert_eq!(changes(&mut bus), [SoundChange::Silent(0)]);
    channel(&mut bus, 0x00E8_40C0, 0x32, 100, 0x8000, 0x00E9_2003);
    write(&mut bus, 0x00E8_40C7, 0x80);
    bus.advance_mfp(100_000);
    assert_eq!(bus.dma_operands(), 0, "it asks only while it plays");
    write(&mut bus, 0x00E9_2001, 2);
    assert_eq!(read(&mut bus, 0x00E9_2001), 0x40);
    assert_eq!(changes(&mut bus), [SoundChange::Playing(true)]);
    assert_eq!(bus.take_waits(), 0);
    // Two samples of 640 cycles in a byte.
    bus.advance_mfp(50 * 1_280);
    let half = changes(&mut bus);
    assert!((49..=51).contains(&half.len()), "{}", half.len());
    bus.advance_mfp(60 * 1_280);
    let rest = changes(&mut bus);
    let all: Vec<_> = (0..100).map(SoundChange::Samples).collect();
    assert_eq!([half, rest].concat(), all);
    // The 68000 waited 12.1 cycles for each byte that the DMA controller moved.
    assert_eq!(bus.take_waits(), 1_210);
    assert_eq!(read(&mut bus, 0x00E8_40C0) & 0x90, 0x80);
    write(&mut bus, 0x00E9_2001, 1);
    assert_eq!(changes(&mut bus), [SoundChange::Playing(false)]);
}

#[test]
fn two_pins_of_the_fm_chip_steer_others() {
    let mut bus = RamBus::xvi();
    bus.listen();
    changes(&mut bus);
    write(&mut bus, 0x00E9_4007, 0x80);
    let ready = |bus: &mut RamBus| {
        command(bus, &[0x04, 0]);
        read(bus, 0x00E9_4003) & 0x20 != 0
    };
    assert!(!ready(&mut bus));
    write(&mut bus, 0x00E9_0001, 0x1B);
    write(&mut bus, 0x00E9_0003, 0xC0);
    assert!(ready(&mut bus));
    assert_eq!(
        changes(&mut bus),
        [SoundChange::Fm(0x1B, 0xC0), SoundChange::Rate(7812)]
    );
    write(&mut bus, 0x00E9_0003, 0x80);
    assert!(!ready(&mut bus));
    assert_eq!(changes(&mut bus), [SoundChange::Fm(0x1B, 0x80)]);
    // Port C alone changes where it is heard.
    write(&mut bus, 0x00E9_A007, 0x02);
    assert_eq!(changes(&mut bus), [SoundChange::Silent(1)]);
}

#[test]
fn timer_a_of_the_fm_chip_reaches_the_cpu() {
    let mut bus = RamBus::xvi();
    bus.listen();
    write(&mut bus, 0x00E8_8003, 0);
    write(&mut bus, 0x00E8_8009, 0x08);
    write(&mut bus, 0x00E8_8015, 0x08);
    write(&mut bus, 0x00E8_8007, 0);
    write(&mut bus, 0x00E8_8017, 0x40);
    for (register, value) in [(0x10, 0xFF), (0x11, 0), (0x14, 0x05)] {
        write(&mut bus, 0x00E9_0001, register);
        write(&mut bus, 0x00E9_0003, value);
    }
    changes(&mut bus);
    // 4 units of 160 cycles.
    bus.advance_mfp(639);
    assert_eq!(read(&mut bus, 0x00E9_0003), 0);
    bus.advance_mfp(1);
    assert_eq!(read(&mut bus, 0x00E9_0003), 1);
    assert_eq!(changes(&mut bus), [SoundChange::TimerA]);
    assert_eq!(bus.acknowledge_interrupt(6), Some(0x43));
}

#[test]
fn levels_have_their_order() {
    let mut bus = RamBus::xvi();
    // The DMA controller: a channel without a count is an error.
    write(&mut bus, 0x00E8_4027, 0x65);
    write(&mut bus, 0x00E8_4007, 0x88);
    assert_eq!(bus.pending_interrupt(), Some(3));
    // The general timer of the MIDI board.
    for (register, value) in [(3, 0x80), (1, 0), (9, 0)] {
        write(&mut bus, 0x00EA_FA00 + register, value);
    }
    for (group, port, value) in [(0, 9, 0x80), (0, 0xD, 0x80), (8, 9, 1), (8, 0xB, 0x80)] {
        write(&mut bus, 0x00EA_FA03, group);
        write(&mut bus, 0x00EA_FA00 + port, value);
    }
    bus.advance_mfp(1_000);
    assert_eq!(bus.pending_interrupt(), Some(4));
    assert!(bus.acknowledge_interrupt(4).is_some());
    assert_eq!(bus.acknowledge_interrupt(3), Some(0x65));
    assert_eq!(bus.acknowledge_interrupt(2), None);
    assert_eq!(bus.acknowledge_interrupt(7), None);
    start_timer(&mut bus);
    bus.advance_mfp(101_000);
    assert_eq!(bus.pending_interrupt(), Some(6));
}

#[test]
fn a_state_with_another_memory_is_refused() {
    use xnr_types::keep::{Keep, Source};
    let stored = |bus: &RamBus| {
        let mut bytes = Vec::new();
        bus.store(&mut bytes);
        bytes
    };
    let mut bus = RamBus::xvi();
    bus.advance_mfp(123_456);
    write(&mut bus, 0x00E8_E00D, 0x31);
    write(&mut bus, 0x00E9_A005, 0x31);
    let bytes = stored(&bus);
    let mut other = RamBus::xvi();
    assert_eq!(other.take_back(&mut Source(&bytes)), Ok(()));
    bus.advance_mfp(1_000_000);
    other.advance_mfp(1_000_000);
    assert_eq!(stored(&bus), stored(&other));

    type Damage = fn(&mut RamBus);
    let damages: [Damage; 6] = [
        |bus| bus.video.as_mut().unwrap().truncate(16),
        |bus| bus.sprite.as_mut().unwrap().push(0),
        |bus| bus.sprite = None,
        |bus| bus.clock_mhz = 0,
        |bus| bus.clock_rem = -1,
        |bus| bus.elapsed = 0,
    ];
    for (number, damage) in damages.into_iter().enumerate() {
        let mut broken = bus.clone();
        damage(&mut broken);
        let result = RamBus::xvi().take_back(&mut Source(&stored(&broken)));
        assert_eq!(result.is_ok(), number == 5, "{number}");
    }
}

#[test]
fn the_engines_of_serenity_are_there_only_when_mapped() {
    let mut bus = RamBus::xvi();
    // Without it nothing drives the lines there.
    assert_eq!(read(&mut bus, 0x00EB_702C), 0xFF);
    bus.fit(Hardware {
        cpu: CpuModel::Mc68030,
        sylvia: true,
        olivia: true,
        mercury: false,
        no_bus_waits: false,
    });
    assert_eq!(bus.engines(), (true, true));
    assert_eq!(bus.clock_mhz(), 25);
    // Olivia's VP_W starts at 256.
    assert_eq!(word(&mut bus, 0x00EB_5028), 256);
    assert_eq!(read(&mut bus, 0x00EB_702C), 0);
}

/// A picture in RAM goes to Sylvia, and comes over the next whole frame.
#[test]
fn a_sprite_of_sylvia_is_on_the_picture_after_the_frame() {
    let mut bus = RamBus::xvi();
    bus.fit(Hardware {
        cpu: CpuModel::Mc68030,
        sylvia: true,
        olivia: false,
        mercury: false,
        no_bus_waits: false,
    });
    bus.show_screen();
    // A 2 × 2 picture of white at $8000.
    for at in 0..4 {
        write_word(&mut bus, 0x8000 + at * 2, 0xF800);
    }
    let base = 0x00EB_7000;
    write(&mut bus, base + 0x002, 7);
    write_word(&mut bus, base + 0x01C, 2);
    write_word(&mut bus, base + 0x01E, 2);
    write_word(&mut bus, base + 0x020, 0x0001);
    write(&mut bus, base, 0x01);
    assert_eq!(read(&mut bus, base + 0x02C), 1);
    write(&mut bus, base + 0x018, 0x00);
    write(&mut bus, base + 0x019, 0x80);
    write(&mut bus, base + 0x01A, 0x00);
    write(&mut bus, base, 0x04);
    write_word(&mut bus, base + 0x004, 10);
    write_word(&mut bus, base + 0x006, 20);
    write(&mut bus, base + 0x014, 255);
    write(&mut bus, base + 0x012, 0x04);
    write(&mut bus, base, 0x08);
    let frames = bus.frames();
    while bus.frames() == frames {
        bus.advance_mfp(1_000);
    }
    let picture = bus.picture().unwrap();
    let at = |x: usize, y: usize| picture.pixels[y * picture.width + x];
    assert_eq!(at(10, 20), 0xF800);
    assert_eq!(at(11, 21), 0xF800);
    assert_ne!(at(12, 20), 0xF800);
}

fn with_mercury() -> RamBus {
    let mut bus = RamBus::xvi();
    bus.fit(Hardware {
        mercury: true,
        ..Hardware::default()
    });
    bus
}

#[test]
fn the_mercury_unit_is_there_only_when_it_is_fitted() {
    let status = GuestAddr(0x00EC_C0A1);
    assert!(RamBus::xvi().read_byte(status).is_err());
    assert_eq!(with_mercury().read_byte(status), Ok(0x0F));
}

#[test]
fn dma_channel_2_feeds_the_pcm_of_the_mercury_unit_at_its_rate() {
    let mut bus = with_mercury();
    let words: [u16; 4] = [0x0100, 0x0200, 0x0300, 0x0400];
    for (at, word) in (0x2000..).step_by(2).zip(words) {
        bus.write_word(GuestAddr(at), word).unwrap();
    }
    // Stereo at 48 kHz.
    bus.write_byte(GuestAddr(0x00EC_C091), 0xB2).unwrap();
    let dma = 0x00E8_4080;
    bus.write_byte(GuestAddr(dma + 0x04), 0x88).unwrap();
    bus.write_byte(GuestAddr(dma + 0x05), 0x12).unwrap();
    bus.write_byte(GuestAddr(dma + 0x06), 0x04).unwrap();
    bus.write_word(GuestAddr(dma + 0x0A), 4).unwrap();
    bus.write_long(GuestAddr(dma + 0x0C), 0x2000).unwrap();
    bus.write_long(GuestAddr(dma + 0x14), 0x00EC_C080).unwrap();
    bus.write_byte(GuestAddr(dma + 0x07), 0x80).unwrap();
    bus.listen();
    bus.take_sound();
    // Two frames are due after 1/24000 s, which is 417 cycles.
    bus.advance_mfp(500);
    let frames: Vec<_> = bus
        .take_sound()
        .into_iter()
        .filter_map(|event| match event.change {
            SoundChange::Pcm(left, right) => Some((left, right)),
            _ => None,
        })
        .collect();
    assert_eq!(frames, [(0x0100, 0x0200), (0x0300, 0x0400)]);
    assert_eq!(bus.read_byte(GuestAddr(dma)).unwrap() & 0x80, 0x80);
}

#[test]
fn the_sampling_clock_of_the_mercury_unit_shows_on_pcl_of_channel_2() {
    let status = GuestAddr(0x00E8_4080);
    let edges = |bus: &mut RamBus| {
        let mut last = bus.read_byte(status).unwrap() & 1;
        let mut edges = 0;
        // A thousandth of a second in steps of 10 cycles.
        for _ in 0..1_000 {
            bus.advance_mfp(10);
            let now = bus.read_byte(status).unwrap() & 1;
            edges += u32::from(now != last);
            last = now;
        }
        edges
    };
    // 44.1 kHz has 88.2 edges in that time.
    assert!((87..=89).contains(&edges(&mut with_mercury())));
    assert_eq!(edges(&mut RamBus::xvi()), 0);
}

#[test]
fn a_timer_of_the_mercury_unit_asks_at_level_4() {
    let mut bus = with_mercury();
    for (register, value) in [(0x26, 0xFF), (0x27, 0x0A)] {
        bus.write_byte(GuestAddr(0x00EC_C0C1), register).unwrap();
        bus.write_byte(GuestAddr(0x00EC_C0C3), value).unwrap();
    }
    bus.write_byte(GuestAddr(0x00EC_C0B1), 0x44).unwrap();
    bus.advance_mfp(3_200);
    assert_eq!(bus.pending_interrupt(), Some(4));
    assert_eq!(bus.acknowledge_interrupt(4), Some(0x44));
    assert_eq!(bus.pending_interrupt(), None);
}

/// The waits of the 68000 by place, in 1/40 of a cycle: DRAM 1/8, TVRAM 2,
/// the DMA controller 15, the sprite registers 3.75, the SRAM 2 twice.
#[test]
fn the_68000_waits_by_place() {
    let mut bus = RamBus::xvi();
    for (address, cycles) in [
        (0x0000_1000, 0),
        (0x00E0_0000, 2),
        (0x00E8_4000, 15),
        (0x00EB_0000, 3),
        (0x00ED_0000, 2),
    ] {
        bus.wait_for(GuestAddr(address), 1);
        assert_eq!(bus.take_waits(), cycles, "{address:06X}");
    }
    // Eight refreshes are one cycle.
    bus.wait_for(GuestAddr(0x1000), 8);
    assert_eq!(bus.take_waits(), 1);
    bus.set_bus_waits(false);
    bus.wait_for(GuestAddr(0x00E8_4000), 1);
    assert_eq!(bus.take_waits(), 0);
}
