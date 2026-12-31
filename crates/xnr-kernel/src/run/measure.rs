//! The same work on M0 and on M3, for a script that measures (PERF-002).
//!
//! Both use the CPU and the devices of XNR, so that what differs is the ROM
//! and the OS. The work is a guest that runs until it leaves its marker, from
//! its first `_MKDIR` on, or a number of pictures of a game. The script holds
//! the program at both ends of the work and reads its processor time there.

use std::io::{BufRead, Write};

use super::*;
use crate::input::InputEvent;
use crate::m0::{machine_turn, Machine};
use crate::shell::Session;
use crate::HostFolder;

const MARKER_AT: u32 = 0xFE0;
const MKDIR: u16 = 0xFF39;

#[derive(Default)]
struct Count {
    turns: u64,
    calls: u64,
    /// Turns below the guest or in the ROM, when they are looked at.
    system: u64,
}

struct Measured<'a> {
    bus: &'a mut RamBus,
    pc: u32,
}

/// One machine or the other. `turn` says whether a call was answered.
enum On<'a> {
    M0(Box<Machine>),
    M3(&'a mut Started),
}

impl On<'_> {
    fn look(&mut self) -> Measured<'_> {
        match self {
            On::M0(machine) => Measured {
                pc: machine.cpu.pc().0 & 0xFF_FFFF,
                bus: &mut machine.bus,
            },
            On::M3(machine) => Measured {
                pc: machine.cpu.pc().0 & 0xFF_FFFF,
                bus: &mut machine.bus,
            },
        }
    }

    fn turn(&mut self) -> bool {
        match self {
            On::M0(machine) => {
                assert!(machine_turn(machine), "M0 stopped");
                false
            }
            On::M3(machine) => {
                let place = (machine.table, machine.slot);
                let (cpu, bus) = (&mut machine.cpu, &mut machine.bus);
                match step_m3(cpu, bus, &mut machine.service, place, PLAIN_WAIT) {
                    M3Step::Continue | M3Step::Waiting => false,
                    M3Step::Answered => {
                        machine.service.output.clear();
                        true
                    }
                    M3Step::Exited(code) => panic!("the guest ended with {code}"),
                    M3Step::Failed(error) => panic!("{error:?}"),
                }
            }
        }
    }

    fn frames(&mut self, frames: u64, count: &mut Count, floor: Option<u32>) {
        let until = self.look().bus.frames() + frames;
        while self.look().bus.frames() < until {
            self.counted(count, floor);
        }
    }

    fn counted(&mut self, count: &mut Count, floor: Option<u32>) {
        if let Some(floor) = floor {
            let pc = self.look().pc;
            count.system += u64::from(!(floor..0xC0_0000).contains(&pc));
        }
        count.turns += 1;
        count.calls += u64::from(self.turn());
    }

    fn long(&mut self, at: u32) -> u32 {
        let bus = self.look().bus;
        (0..4).fold(0, |all, k| {
            all << 8 | u32::from(bus.read_byte(GuestAddr(at + k)).unwrap_or(0))
        })
    }

    /// To the first `_MKDIR`, whose place in the guest is given.
    fn reach_work(&mut self) -> u32 {
        loop {
            let look = self.look();
            let pc = look.pc;
            if pc < 0xC0_0000 && look.bus.read_word(GuestAddr(pc)) == Ok(MKDIR) {
                return pc;
            }
            self.turn();
        }
    }
}

/// Say that an end of the work is reached, and wait for the script.
fn hold(name: &str) {
    println!("@{name}");
    std::io::stdout().flush().unwrap();
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).unwrap();
}

/// Of the graphic screen, and of the first 30 lines of the text screen: below
/// them M0 shows the function keys.
fn digests(on: &mut On) -> [String; 2] {
    let bus = on.look().bus;
    let mut part = |starts: &[u32], length: u32| {
        let all = starts.iter().flat_map(|at| *at..at + length);
        let bytes: Vec<u8> = all
            .map(|at| bus.read_byte(GuestAddr(at)).unwrap_or(0))
            .collect();
        xnr_iocs::sha256_hex(&bytes)
    };
    [
        part(&[0xC0_0000], 0x8_0000),
        part(&[0xE0_0000, 0xE2_0000], 30 * 16 * 128),
    ]
}

fn var(key: &str) -> Option<String> {
    std::env::var(key).ok()
}

fn file(key: &str) -> Vec<u8> {
    std::fs::read(var(key).expect(key)).expect(key)
}

/// The work of XNR_FRAMES pictures after the steps of XNR_STEPS: a number of
/// pictures to let pass, or a key code after `k`.
fn game(mut on: On) {
    for step in var("XNR_STEPS").unwrap_or_default().split_whitespace() {
        match step.strip_prefix('k') {
            Some(code) => {
                let code = u8::from_str_radix(code, 16).unwrap();
                InputEvent::Key(code).act(on.look().bus);
            }
            None => on.frames(step.parse().unwrap(), &mut Count::default(), None),
        }
    }
    let frames = var("XNR_FRAMES").unwrap().parse().unwrap();
    let before = on.look().bus.elapsed();
    let mut count = Count::default();
    hold("begin");
    on.frames(frames, &mut count, None);
    hold("end");
    report(&mut on, before, &count, "");
}

fn guest(mut on: On) {
    let marker = u32::from_be_bytes(var("XNR_MARK").unwrap().into_bytes().try_into().unwrap());
    let place = on.reach_work();
    // The guest is far less than this long, and nothing else runs right below.
    let floor = var("XNR_COUNT").map(|_| place.saturating_sub(0x1_0000).max(0x1_0000));
    let before = on.look().bus.elapsed();
    let mut count = Count::default();
    hold("begin");
    while on.long(MARKER_AT) != marker {
        for _ in 0..200 {
            on.counted(&mut count, floor);
        }
    }
    hold("end");
    let (at, length) = (on.long(MARKER_AT + 4), on.long(MARKER_AT + 8));
    let bus = on.look().bus;
    let table: Vec<u8> = (at..at + length)
        .map(|at| bus.read_byte(GuestAddr(at)).unwrap())
        .collect();
    if let Some(path) = var("XNR_TABLE") {
        std::fs::write(path, &table).unwrap();
    }
    report(&mut on, before, &count, &xnr_iocs::sha256_hex(&table));
}

fn report(on: &mut On, before: u64, count: &Count, table: &str) {
    let cycles = on.look().bus.elapsed() - before;
    let [graphic, text] = digests(on);
    println!(
        "@done turns={} calls={} system={} cycles={cycles} table={table} graphic={graphic} text={text}",
        count.turns, count.calls, count.system
    );
}

/// A script that measures starts this, with what to run in the environment.
#[test]
#[ignore]
fn work_from_the_environment() {
    let is_game = var("XNR_FRAMES").is_some();
    let work = |on: On| if is_game { game(on) } else { guest(on) };
    hold("start");
    let mode = var("XNR_MODE").unwrap();
    if mode != "m3" {
        let images = (file("XNR_IPL"), file("XNR_DISK"), file("XNR_CGROM"));
        let machine = Machine::new(images, mode == "m1").unwrap();
        return work(On::M0(Box::new(machine)));
    }
    let font = FontSource::user(file("XNR_CGROM"));
    let folder = HostFolder::new(var("XNR_DRIVE").unwrap().as_ref(), true).unwrap();
    let drives = vec![Some(folder.into())];
    if !is_game {
        let mut started = start(
            &file("XNR_GUEST"),
            Kind::X,
            font,
            drives,
            GuestMemory::default(),
            xnr_machine::Hardware::default(),
        )
        .unwrap();
        return work(On::M3(&mut started));
    }
    let path = crate::guest_text("path=A:\\;A:\\SYS;A:\\BIN;").unwrap();
    let mut session = Session::with_variables(font, drives, vec![path]).unwrap();
    for line in var("XNR_BEFORE").unwrap_or_default().split('|') {
        if !line.is_empty() {
            session.line(line, &mut |_| ());
        }
    }
    let started = session.begin_script(&var("XNR_LINE").unwrap()).unwrap();
    work(On::M3(started.unwrap()));
}
