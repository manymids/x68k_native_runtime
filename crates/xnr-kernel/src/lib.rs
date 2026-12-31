//! Layout accessors and the P1 synthetic boot.
//!
//! Offsets come from `spec/layout/*.yaml`. Boot code names those fields and
//! does not repeat their numeric offsets.

mod boot;
mod clock;
mod console;
mod cost;
mod cursor;
mod diff;
mod dos;
mod drive;
mod driver;
mod entry;
mod floppy;
mod fonts;
mod graphic;
mod hook;
mod image;
mod input;
mod keyboard;
mod layout;
mod limits;
mod load;
mod m0;
mod memory;
mod mouse;
mod process;
mod raster;
#[cfg(test)]
mod reference;
mod run;
mod running;
mod scenario;
mod service;
mod shell;
mod sjis_table;
mod sound;
mod sprite;
mod state;
mod text;
mod text_conv;
mod vfs;
mod video;
mod watch;

pub use boot::{synthetic_boot, BootImage};
pub use diff::{compare, Cells, Diff, Observation};
pub use dos::{XnrSvcHandler, DRIVES, EXT_DRIVES};
pub use drive::Drive;
pub use driver::{StartError, DRIVERS_MAX};
pub use entry::{publish_entry, EntryError, EntryRegs, StartArgs};
pub use fonts::MissingFont;
pub use image::DiskImage;
pub use input::{parse_events, InputEvent, InputLog};
pub use layout::{walk_blocks, AccessError, Field, Layout, Layouts};
pub use limits::{Control, Limits, Usage};
pub use load::Kind;
pub use load::{load_x, LoadError, Loaded};
pub use m0::{boot_m0, boot_m1, M0Error, M0Stop, M1Stop, M0_STEP_LIMIT};
pub use run::{
    run_program, run_program_on, run_program_watched, run_program_watched_with_steps, run_x,
    run_x_on, run_x_with_input, FaultKind, GuestOutput, Output, RunError, Typed, Typist,
    ENVIRONMENT_ROOM,
};
pub use running::{Hit, Running, Stop};
pub use scenario::{
    play, run_scenario, run_scenario_m3, ScenarioError, ScriptEnd, Snapshot, Snapshots, REGIONS,
};
pub use service::P1Service;
pub use shell::{to_guest as guest_text, Display, Reply, Session, LINE_MAX, PATH};
pub use state::StateError;
pub use vfs::{HostFolder, Kept};
pub use watch::{Answer, Call, Family, Happening, Watcher, Way};
pub use xnr_machine::{
    GuestMemory, Hardware, Messages, Picture, SoundChange, SoundEvent, TimePolicy,
};
pub use xnr_types::CpuModel;

/// The DOS calls the runtime answers, by the low byte of their word. One that
/// is answered for some of its uses only is among them.
pub fn dos_calls() -> Vec<u32> {
    let answered = |low: &u32| {
        // Three that only a driver of the guest answers (`driver.rs`).
        if let 3..=5 = low {
            return false;
        }
        let opcode = 0xFF00 | *low as u16;
        xnr_abi::p1_call(xnr_cpu::GatewayCall::Dos { opcode }, 0)
    };
    (0..0x100).filter(answered).collect()
}

/// The IOCS calls the runtime answers on an X68000, which is the machine that
/// `describe` speaks of.
pub fn iocs_calls() -> Vec<u32> {
    (0..0x100)
        .filter(|call| xnr_abi::iocs_call_on(xnr_types::CpuModel::Mc68000, *call))
        .collect()
}

/// The numbers of FE the runtime answers, by the low byte of their word.
pub fn fe_calls() -> Vec<u32> {
    (0..0x100)
        .filter(|low| xnr_abi::fe_call(0xFE00 | *low as u16))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::dos_calls;

    /// The calls from `$FF50` on stand again from `$FF80` on: one of the two is
    /// offered when the other is, and no number that has no answer.
    #[test]
    fn a_call_is_offered_under_both_its_numbers_or_none() {
        let calls = dos_calls();
        for low in 0x50..0x80 {
            let both = (calls.contains(&low), calls.contains(&(low + 0x30)));
            assert!(both.0 == both.1, "$FF{low:02X}: {both:?}");
        }
    }
}
