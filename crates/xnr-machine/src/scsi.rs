//! The place of an external SCSI board (`$EA0000`–`$EA1FFF`), with none in it.
//!
//! A CZ-6BS1 shows itself by the text `SCSIEX` at `$EA0044`. XNR has no such
//! board, so nothing here may look like one: every byte reads 0. The sources
//! are in `docs/device-sources.md`.

pub const BASE: u32 = 0x00EA_0000;
pub const LEN: u32 = 0x2000;

pub fn read(_address: u32) -> u8 {
    0
}
