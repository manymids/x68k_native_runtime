//! Subset parser for the layout YAML in `spec/layout/`.
//!
//! Each file is a list of maps. This reader keeps `id`, `name`, `offset` and
//! `width`. It is not a general YAML parser.

use xnr_machine::{BusError, RamBus};
use xnr_types::{GuestAddr, GuestLen};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub id: String,
    pub name: String,
    pub offset: u32,
    pub width: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct Layout {
    fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccessError {
    Parse { line: usize, reason: &'static str },
    UnknownField,
    NoWidth,
    Width,
    Align,
    Range,
    StepLimit,
    Cycle,
}

#[derive(Debug, Clone)]
pub struct Layouts {
    pub vectors: Layout,
    pub oswork: Layout,
    pub memblk: Layout,
    pub psp: Layout,
    pub iocswork: Layout,
}

impl Layouts {
    pub fn builtin() -> Result<Self, AccessError> {
        Ok(Self {
            vectors: Layout::parse(include_str!("../../../spec/layout/vectors.yaml"))?,
            oswork: Layout::parse(include_str!("../../../spec/layout/oswork.yaml"))?,
            memblk: Layout::parse(include_str!("../../../spec/layout/memblk.yaml"))?,
            psp: Layout::parse(include_str!("../../../spec/layout/psp.yaml"))?,
            iocswork: Layout::parse(include_str!("../../../spec/layout/iocswork.yaml"))?,
        })
    }
}

impl Layout {
    pub fn parse(text: &str) -> Result<Self, AccessError> {
        let mut fields = Vec::new();
        let mut current: Option<Partial> = None;
        for (index, line) in text.lines().enumerate() {
            let line_no = index + 1;
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("- id:") {
                if let Some(partial) = current.take() {
                    fields.push(partial.finish(line_no)?);
                }
                current = Some(Partial::new(rest.trim(), line_no));
                continue;
            }
            let Some(partial) = current.as_mut() else {
                return Err(AccessError::Parse {
                    line: line_no,
                    reason: "key outside a field",
                });
            };
            let Some((key, value)) = trimmed.split_once(':') else {
                return Err(AccessError::Parse {
                    line: line_no,
                    reason: "expected key",
                });
            };
            partial.set(key.trim(), value.trim(), line_no)?;
        }
        if let Some(partial) = current.take() {
            fields.push(partial.finish(0)?);
        }
        Ok(Self { fields })
    }

    pub fn fields(&self) -> &[Field] {
        &self.fields
    }

    pub fn get(&self, name: &str) -> Result<&Field, AccessError> {
        self.fields
            .iter()
            .find(|field| field.name == name)
            .ok_or(AccessError::UnknownField)
    }
}

struct Partial {
    id: String,
    name: Option<String>,
    offset: Option<u32>,
    width: Option<u32>,
    saw_width: bool,
    line: usize,
}

impl Partial {
    fn new(id: &str, line: usize) -> Self {
        Self {
            id: id.to_string(),
            name: None,
            offset: None,
            width: None,
            saw_width: false,
            line,
        }
    }

    fn set(&mut self, key: &str, value: &str, line: usize) -> Result<(), AccessError> {
        match key {
            "name" => self.name = Some(value.to_string()),
            "offset" => self.offset = Some(parse_u32(value, line)?),
            "width" => {
                self.saw_width = true;
                self.width = if value == "null" {
                    None
                } else {
                    Some(parse_u32(value, line)?)
                };
            }
            _ => {}
        }
        Ok(())
    }

    fn finish(self, line: usize) -> Result<Field, AccessError> {
        let line = if line == 0 { self.line } else { line };
        let name = self.name.ok_or(AccessError::Parse {
            line,
            reason: "field has no name",
        })?;
        let offset = self.offset.ok_or(AccessError::Parse {
            line,
            reason: "field has no offset",
        })?;
        if !self.saw_width {
            return Err(AccessError::Parse {
                line,
                reason: "field has no width",
            });
        }
        Ok(Field {
            id: self.id,
            name,
            offset,
            width: self.width,
        })
    }
}

fn parse_u32(value: &str, line: usize) -> Result<u32, AccessError> {
    let (digits, radix) = value
        .strip_prefix("0x")
        .map(|hex| (hex, 16))
        .unwrap_or((value, 10));
    u32::from_str_radix(digits, radix).map_err(|_| AccessError::Parse {
        line,
        reason: "bad number",
    })
}

fn place(base: GuestAddr, field: &Field, width: u32) -> Result<GuestAddr, AccessError> {
    let have = field.width.ok_or(AccessError::NoWidth)?;
    if have != width {
        return Err(AccessError::Width);
    }
    let addr = base
        .checked_add(GuestLen(field.offset))
        .ok_or(AccessError::Range)?;
    if width > 1 && addr.0 & 1 != 0 {
        return Err(AccessError::Align);
    }
    Ok(addr)
}

fn map_bus(_err: BusError) -> AccessError {
    AccessError::Range
}

pub fn read_u8(bus: &mut RamBus, base: GuestAddr, field: &Field) -> Result<u8, AccessError> {
    let addr = place(base, field, 1)?;
    bus.read_byte(addr).map_err(map_bus)
}

pub fn read_u16(bus: &mut RamBus, base: GuestAddr, field: &Field) -> Result<u16, AccessError> {
    let addr = place(base, field, 2)?;
    bus.read_word(addr).map_err(map_bus)
}

pub fn write_u16(
    bus: &mut RamBus,
    base: GuestAddr,
    field: &Field,
    value: u16,
) -> Result<(), AccessError> {
    let addr = place(base, field, 2)?;
    bus.write_word(addr, value).map_err(map_bus)
}

pub fn read_u32(bus: &mut RamBus, base: GuestAddr, field: &Field) -> Result<u32, AccessError> {
    let addr = place(base, field, 4)?;
    bus.read_long(addr).map_err(map_bus)
}

pub fn write_u32(
    bus: &mut RamBus,
    base: GuestAddr,
    field: &Field,
    value: u32,
) -> Result<(), AccessError> {
    let addr = place(base, field, 4)?;
    bus.write_long(addr, value).map_err(map_bus)
}

pub fn write_u8(
    bus: &mut RamBus,
    base: GuestAddr,
    field: &Field,
    value: u8,
) -> Result<(), AccessError> {
    let addr = place(base, field, 1)?;
    bus.write_byte(addr, value).map_err(map_bus)
}

/// Follow `next` until it equals `end`. A header that points at itself is a
/// cycle. Any longer loop stops at `max_steps` instead of hanging.
pub fn walk_blocks(
    bus: &mut RamBus,
    layout: &Layout,
    start: GuestAddr,
    max_steps: u32,
) -> Result<u32, AccessError> {
    let end_field = layout.get("end")?;
    let next_field = layout.get("next")?;
    let mut at = start;
    let mut steps = 0u32;
    while steps < max_steps {
        steps += 1;
        let end = read_u32(bus, at, end_field)?;
        let next = read_u32(bus, at, next_field)?;
        if next == end {
            return Ok(steps);
        }
        let next_addr = GuestAddr(next & xnr_types::AddressMask::MC68000.0);
        if next_addr == at {
            return Err(AccessError::Cycle);
        }
        at = next_addr;
    }
    Err(AccessError::StepLimit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use xnr_types::AddressMask;

    fn bus() -> RamBus {
        RamBus::new(0x1_0000, AddressMask::MC68000)
    }

    #[test]
    fn builtin_offsets_come_from_the_layout_files() {
        let layouts = Layouts::builtin().unwrap();
        let memory_end = layouts.oswork.get("memory_end").unwrap();
        assert_eq!(memory_end.offset, 0x1C00);
        assert_eq!(memory_end.width, Some(4));
        assert_eq!(layouts.vectors.get("reset_pc").unwrap().offset, 4);
        assert_eq!(layouts.memblk.get("next").unwrap().offset, 0x0C);
        assert_eq!(layouts.iocswork.get("led").unwrap().offset, 0x810);
    }

    #[test]
    fn odd_long_and_a_short_field_are_rejected() {
        let layout = Layout::parse(
            "- id: odd\n  offset: 0x1001\n  width: 4\n  name: odd\n\
             - id: wide\n  offset: 0x1000\n  width: 64\n  name: wide\n",
        )
        .unwrap();
        let mut ram = bus();
        assert_eq!(
            read_u32(&mut ram, GuestAddr(0), layout.get("odd").unwrap()),
            Err(AccessError::Align)
        );
        assert_eq!(
            read_u32(&mut ram, GuestAddr(0), layout.get("wide").unwrap()),
            Err(AccessError::Width)
        );
    }

    #[test]
    fn a_field_past_ram_does_not_panic() {
        let layout =
            Layout::parse("- id: hi\n  offset: 0x20000\n  width: 4\n  name: hi\n").unwrap();
        let mut ram = bus();
        assert_eq!(
            write_u32(&mut ram, GuestAddr(0), layout.get("hi").unwrap(), 1),
            Err(AccessError::Range)
        );
    }

    fn put_block(ram: &mut RamBus, layout: &Layout, at: u32, end: u32, next: u32) {
        let base = GuestAddr(at);
        write_u32(ram, base, layout.get("prev").unwrap(), 0).unwrap();
        write_u32(ram, base, layout.get("parent").unwrap(), 0).unwrap();
        write_u32(ram, base, layout.get("end").unwrap(), end).unwrap();
        write_u32(ram, base, layout.get("next").unwrap(), next).unwrap();
    }

    #[test]
    fn a_loop_stops_at_the_step_limit() {
        let layouts = Layouts::builtin().unwrap();
        let mut ram = bus();
        put_block(&mut ram, &layouts.memblk, 0x1000, 0x1100, 0x1200);
        put_block(&mut ram, &layouts.memblk, 0x1200, 0x1300, 0x1000);
        assert_eq!(
            walk_blocks(&mut ram, &layouts.memblk, GuestAddr(0x1000), 8),
            Err(AccessError::StepLimit)
        );
    }

    #[test]
    fn a_self_loop_is_a_cycle_and_a_tail_ends() {
        let layouts = Layouts::builtin().unwrap();
        let mut ram = bus();
        put_block(&mut ram, &layouts.memblk, 0x1000, 0x1100, 0x1000);
        assert_eq!(
            walk_blocks(&mut ram, &layouts.memblk, GuestAddr(0x1000), 8),
            Err(AccessError::Cycle)
        );
        put_block(&mut ram, &layouts.memblk, 0x1000, 0x1800, 0x1800);
        assert_eq!(
            walk_blocks(&mut ram, &layouts.memblk, GuestAddr(0x1000), 8),
            Ok(1)
        );
    }
}
