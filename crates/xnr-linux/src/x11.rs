//! A small client of the X Window System, by its protocol over a Unix socket:
//! one window, a picture put into it, and the keys. It needs no library of the
//! host. The protocol is that of the X Consortium's "X Window System Protocol",
//! version 11, and the file of authority is that of `Xau`.

use std::env;
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;

/// Events that the window asks for.
const KEY_PRESS: u32 = 0x0000_0001;
const KEY_RELEASE: u32 = 0x0000_0002;
const EXPOSURE: u32 = 0x0000_8000;
const STRUCTURE: u32 = 0x0002_0000;
const FOCUS: u32 = 0x0020_0000;

/// Atoms that every server has.
const ATOM: u32 = 4;
const STRING: u32 = 31;
const WM_NAME: u32 = 39;

/// What the window is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A key, by the keycode of the server, and whether it went down.
    Key { code: u8, down: bool, time: u32 },
    /// The window has another size.
    Size { width: u16, height: u16 },
    /// Part of the window has to be drawn again.
    Exposed,
    /// The window lost the keys: what was held is let go.
    Unfocused,
    /// The window manager asks it to close.
    Close,
}

/// How the server keeps a dot of 24 bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Dots {
    /// Bits of a dot in an image: 24 or 32.
    bits: u8,
    big_endian: bool,
    red: u32,
    green: u32,
    blue: u32,
}

pub struct Display {
    stream: UnixStream,
    window: u32,
    gc: u32,
    root_depth: u8,
    dots: Dots,
    /// The longest request, in bytes.
    longest: usize,
    delete: u32,
    protocols: u32,
}

/// A number of the display, from `:0` or `:0.0`.
fn display_number(name: &str) -> Option<u32> {
    let (host, rest) = name.split_once(':')?;
    if !host.is_empty() && host != "unix" {
        return None;
    }
    rest.split('.').next()?.parse().ok()
}

fn pad(length: usize) -> usize {
    (4 - length % 4) % 4
}

/// The cookie of MIT-MAGIC-COOKIE-1 for this display, if a file of authority has it.
fn cookie(number: u32) -> Option<Vec<u8>> {
    let path = env::var_os("XAUTHORITY")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".Xauthority")))?;
    let bytes = fs::read(path).ok()?;
    let mut at = 0;
    let field = |at: &mut usize| -> Option<Vec<u8>> {
        let length = usize::from(u16::from_be_bytes([*bytes.get(*at)?, *bytes.get(*at + 1)?]));
        let value = bytes.get(*at + 2..*at + 2 + length)?.to_vec();
        *at += 2 + length;
        Some(value)
    };
    let wanted = number.to_string().into_bytes();
    let mut any = None;
    while at + 2 <= bytes.len() {
        at += 2; // family
        let _address = field(&mut at)?;
        let display = field(&mut at)?;
        let name = field(&mut at)?;
        let data = field(&mut at)?;
        if name == b"MIT-MAGIC-COOKIE-1" {
            if display == wanted {
                return Some(data);
            }
            any.get_or_insert(data);
        }
    }
    any
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}

/// A request: its words, with the length put into the second half of the first.
struct Request(Vec<u8>);

impl Request {
    fn new(opcode: u8, data: u8) -> Self {
        Self(vec![opcode, data, 0, 0])
    }

    fn u16(mut self, value: u16) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    fn u32(mut self, value: u32) -> Self {
        self.0.extend_from_slice(&value.to_le_bytes());
        self
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        self.0.extend_from_slice(bytes);
        self.0.resize(self.0.len() + pad(bytes.len()), 0);
        self
    }

    fn done(mut self) -> Vec<u8> {
        let words = (self.0.len() / 4) as u16;
        self.0[2..4].copy_from_slice(&words.to_le_bytes());
        self.0
    }
}

impl Display {
    /// Open the display that `DISPLAY` names, with a window of this size.
    pub fn open(title: &str, width: u16, height: u16) -> io::Result<Self> {
        let name = env::var("DISPLAY").map_err(|_| other("DISPLAY is not set"))?;
        let number = display_number(&name)
            .ok_or_else(|| other("only a local DISPLAY such as :0 is supported"))?;
        let socket = format!("/tmp/.X11-unix/X{number}");
        let mut stream = UnixStream::connect(&socket)?;
        let (auth_name, auth_data): (&[u8], Vec<u8>) = match cookie(number) {
            Some(data) => (b"MIT-MAGIC-COOKIE-1", data),
            None => (b"", Vec::new()),
        };
        let mut setup = vec![b'l', 0];
        setup.extend_from_slice(&11u16.to_le_bytes());
        setup.extend_from_slice(&0u16.to_le_bytes());
        setup.extend_from_slice(&(auth_name.len() as u16).to_le_bytes());
        setup.extend_from_slice(&(auth_data.len() as u16).to_le_bytes());
        setup.extend_from_slice(&[0, 0]);
        setup.extend_from_slice(auth_name);
        setup.resize(setup.len() + pad(auth_name.len()), 0);
        setup.extend_from_slice(&auth_data);
        setup.resize(setup.len() + pad(auth_data.len()), 0);
        stream.write_all(&setup)?;
        let mut head = [0u8; 8];
        stream.read_exact(&mut head)?;
        let mut rest = vec![0u8; usize::from(u16_at(&head, 6)) * 4];
        stream.read_exact(&mut rest)?;
        if head[0] != 1 {
            let why =
                String::from_utf8_lossy(&rest[..usize::from(head[1]).min(rest.len())]).to_string();
            return Err(other(&format!(
                "the X server refused the connection: {why}"
            )));
        }
        let (display, root, depth) = Self::parse(stream, &rest)?;
        display.start(root, depth, title, width, height)
    }

    /// The parts of the setup this needs, from the reply after its first 8 bytes.
    fn parse(stream: UnixStream, rest: &[u8]) -> io::Result<(Self, u32, u8)> {
        let broken = || other("the setup of the X server is broken");
        if rest.len() < 32 {
            return Err(broken());
        }
        let base = u32_at(rest, 4);
        let vendor = usize::from(u16_at(rest, 16));
        let longest = usize::from(u16_at(rest, 18)) * 4;
        let formats = usize::from(rest[21]);
        let big_endian = rest[22] == 1;
        let mut at = 32 + vendor + pad(vendor);
        let mut bits_of = Vec::new();
        for _ in 0..formats {
            let format = rest.get(at..at + 8).ok_or_else(broken)?;
            bits_of.push((format[0], format[1]));
            at += 8;
        }
        let screen = rest.get(at..at + 40).ok_or_else(broken)?;
        let root = u32_at(screen, 0);
        let visual = u32_at(screen, 32);
        let root_depth = screen[38];
        let depths = usize::from(screen[39]);
        at += 40;
        let mut masks = None;
        for _ in 0..depths {
            let depth = rest.get(at..at + 8).ok_or_else(broken)?;
            let visuals = usize::from(u16_at(depth, 2));
            at += 8;
            for _ in 0..visuals {
                let one = rest.get(at..at + 24).ok_or_else(broken)?;
                if u32_at(one, 0) == visual {
                    masks = Some((u32_at(one, 8), u32_at(one, 12), u32_at(one, 16)));
                }
                at += 24;
            }
        }
        let (red, green, blue) = masks.ok_or_else(broken)?;
        let bits = bits_of
            .iter()
            .find(|(depth, _)| *depth == root_depth)
            .map(|(_, bits)| *bits)
            .ok_or_else(broken)?;
        if root_depth < 15 || !matches!(bits, 16 | 24 | 32) {
            return Err(other("the X server has no true colour of 15 bits or more"));
        }
        let display = Self {
            stream,
            window: base | 1,
            gc: base | 2,
            root_depth,
            dots: Dots {
                bits,
                big_endian,
                red,
                green,
                blue,
            },
            longest,
            delete: 0,
            protocols: 0,
        };
        Ok((display, root, root_depth))
    }

    fn send(&mut self, request: Vec<u8>) -> io::Result<()> {
        self.stream.write_all(&request)
    }

    /// An atom by its name, waiting for the answer. Only before events come.
    fn atom(&mut self, name: &str) -> io::Result<u32> {
        let request = Request::new(16, 0)
            .u16(name.len() as u16)
            .u16(0)
            .bytes(name.as_bytes())
            .done();
        self.send(request)?;
        loop {
            let mut reply = [0u8; 32];
            self.stream.read_exact(&mut reply)?;
            let extra = u32_at(&reply, 4) as usize * 4;
            if reply[0] == 1 {
                let mut skip = vec![0; extra];
                self.stream.read_exact(&mut skip)?;
                return Ok(u32_at(&reply, 8));
            }
            if reply[0] == 0 {
                return Err(other("the X server did not give an atom"));
            }
        }
    }

    fn start(
        mut self,
        root: u32,
        depth: u8,
        title: &str,
        width: u16,
        height: u16,
    ) -> io::Result<Self> {
        let events = KEY_PRESS | KEY_RELEASE | EXPOSURE | STRUCTURE | FOCUS;
        let window = Request::new(1, depth)
            .u32(self.window)
            .u32(root)
            .u16(0)
            .u16(0)
            .u16(width)
            .u16(height)
            .u16(0)
            .u16(1)
            .u32(0)
            // The background, and the events.
            .u32(0x0000_0002 | 0x0000_0800)
            .u32(0)
            .u32(events)
            .done();
        self.send(window)?;
        // Black to draw with, where the picture is not.
        let gc = Request::new(55, 0)
            .u32(self.gc)
            .u32(self.window)
            .u32(0x0000_0004)
            .u32(0)
            .done();
        self.send(gc)?;
        self.protocols = self.atom("WM_PROTOCOLS")?;
        self.delete = self.atom("WM_DELETE_WINDOW")?;
        let utf8 = self.atom("UTF8_STRING")?;
        let net_name = self.atom("_NET_WM_NAME")?;
        let ascii: String = title
            .chars()
            .map(|c| if c.is_ascii() { c } else { '?' })
            .collect();
        self.property(WM_NAME, STRING, 8, ascii.as_bytes())?;
        self.property(net_name, utf8, 8, title.as_bytes())?;
        let delete = self.delete.to_le_bytes();
        self.property(self.protocols, ATOM, 32, &delete)?;
        self.send(Request::new(8, 0).u32(self.window).done())?;
        Ok(self)
    }

    fn property(&mut self, name: u32, kind: u32, format: u8, data: &[u8]) -> io::Result<()> {
        let units = data.len() / usize::from(format / 8);
        let request = Request::new(18, 0)
            .u32(self.window)
            .u32(name)
            .u32(kind)
            .u32(u32::from(format))
            .u32(units as u32)
            .bytes(data)
            .done();
        // The format is one byte and three of padding: put it in its place.
        let mut request = request;
        request[16..20].copy_from_slice(&[format, 0, 0, 0]);
        self.send(request)
    }

    /// Another handle on the same connection, to read events from.
    pub fn events(&self) -> io::Result<Events> {
        Ok(Events {
            stream: self.stream.try_clone()?,
            delete: self.delete,
            protocols: self.protocols,
        })
    }

    /// A dot of RGB565 as the server keeps it.
    fn pixel(&self, dot: u16) -> u32 {
        let spread = |value: u32, bits: u32, mask: u32| {
            if mask == 0 {
                return 0;
            }
            let shift = mask.trailing_zeros();
            let width = (mask >> shift).count_ones();
            let full = if width >= bits {
                value << (width - bits) | value >> (2 * bits).saturating_sub(width).min(bits)
            } else {
                value >> (bits - width)
            };
            (full << shift) & mask
        };
        let dot = u32::from(dot);
        spread(dot >> 11, 5, self.dots.red)
            | spread(dot >> 5 & 63, 6, self.dots.green)
            | spread(dot & 31, 5, self.dots.blue)
    }

    /// Put `pixels` (RGB565, `width` by `height`) into a window of
    /// `window_width` by `window_height`, as large as it fits at 4 by 3, with
    /// black around it.
    pub fn show(
        &mut self,
        pixels: &[u16],
        (width, height): (usize, usize),
        (window_width, window_height): (u16, u16),
    ) -> io::Result<()> {
        if width == 0 || height == 0 || window_width == 0 || window_height == 0 {
            return Ok(());
        }
        let (out_w, out_h) = fit((window_width, window_height));
        let left = (window_width - out_w) / 2;
        let top = (window_height - out_h) / 2;
        self.black(window_width, window_height, (left, top, out_w, out_h))?;
        let bytes = usize::from(self.dots.bits / 8);
        let row_bytes = usize::from(out_w) * bytes;
        let row_bytes_padded = row_bytes + pad(row_bytes);
        let room = self.longest.saturating_sub(24).max(row_bytes_padded);
        let rows_per = (room / row_bytes_padded).max(1);
        let looks: Vec<u32> = (0..=u16::MAX).map(|dot| self.pixel(dot)).collect();
        let mut row = 0usize;
        while row < usize::from(out_h) {
            let rows = rows_per.min(usize::from(out_h) - row);
            let mut data = Vec::with_capacity(rows * row_bytes_padded);
            for y in row..row + rows {
                let source_y = y * height / usize::from(out_h);
                let line = &pixels[source_y * width..][..width];
                for x in 0..usize::from(out_w) {
                    let look = looks[usize::from(line[x * width / usize::from(out_w)])];
                    let bytes_of = if self.dots.big_endian {
                        look.to_be_bytes()
                    } else {
                        look.to_le_bytes()
                    };
                    match (bytes, self.dots.big_endian) {
                        (4, _) => data.extend_from_slice(&bytes_of),
                        (3, false) => data.extend_from_slice(&bytes_of[..3]),
                        (3, true) => data.extend_from_slice(&bytes_of[1..]),
                        (_, false) => data.extend_from_slice(&bytes_of[..2]),
                        (_, true) => data.extend_from_slice(&bytes_of[2..]),
                    }
                }
                data.resize(data.len() + pad(row_bytes), 0);
            }
            let request = Request::new(72, 2)
                .u32(self.window)
                .u32(self.gc)
                .u16(out_w)
                .u16(rows as u16)
                .u16(left)
                .u16(top + row as u16)
                // The left pad, the depth, and two bytes of nothing.
                .u32(u32::from(self.root_depth) << 8)
                .bytes(&data)
                .done();
            self.send(request)?;
            row += rows;
        }
        self.stream.flush()
    }

    /// Black where the picture is not.
    fn black(
        &mut self,
        width: u16,
        height: u16,
        (x, y, w, h): (u16, u16, u16, u16),
    ) -> io::Result<()> {
        let mut rects = Vec::new();
        let mut add = |rx: u16, ry: u16, rw: u16, rh: u16| {
            if rw > 0 && rh > 0 {
                rects.push((rx, ry, rw, rh));
            }
        };
        add(0, 0, width, y);
        add(0, y + h, width, height - y - h);
        add(0, y, x, h);
        add(x + w, y, width - x - w, h);
        if rects.is_empty() {
            return Ok(());
        }
        let mut request = Request::new(70, 0).u32(self.window).u32(self.gc);
        for (rx, ry, rw, rh) in rects {
            request = request.u16(rx).u16(ry).u16(rw).u16(rh);
        }
        self.send(request.done())
    }
}

/// The largest 4:3 rectangle in a window, as the screen of an X68000 is.
pub fn fit((width, height): (u16, u16)) -> (u16, u16) {
    let (w, h) = (u32::from(width), u32::from(height));
    if w * 3 > h * 4 {
        ((h * 4 / 3) as u16, height)
    } else {
        (width, (w * 3 / 4) as u16)
    }
}

pub struct Events {
    stream: UnixStream,
    delete: u32,
    protocols: u32,
}

impl Events {
    /// The next event that this client takes. `None` at the end of the
    /// connection.
    pub fn next(&mut self) -> Option<Event> {
        loop {
            let mut event = [0u8; 32];
            self.stream.read_exact(&mut event).ok()?;
            let kind = event[0] & 0x7F;
            match kind {
                0 => eprintln!(
                    "xnr-window: the X server refused request {} (error {}, value {:#x})",
                    event[10],
                    event[1],
                    u32_at(&event, 4)
                ),
                // An error, or a reply that nobody waits for: skip what follows.
                1 => {
                    let mut skip = vec![0; u32_at(&event, 4) as usize * 4];
                    self.stream.read_exact(&mut skip).ok()?;
                }
                2 | 3 => {
                    return Some(Event::Key {
                        code: event[1],
                        down: kind == 2,
                        time: u32_at(&event, 4),
                    })
                }
                10 => return Some(Event::Unfocused),
                12 => return Some(Event::Exposed),
                22 => {
                    return Some(Event::Size {
                        width: u16_at(&event, 20),
                        height: u16_at(&event, 22),
                    })
                }
                33 if u32_at(&event, 8) == self.protocols && u32_at(&event, 12) == self.delete => {
                    return Some(Event::Close)
                }
                _ => {}
            }
        }
    }
}

fn other(why: &str) -> io::Error {
    io::Error::other(why.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_local_display_has_a_number() {
        assert_eq!(display_number(":0"), Some(0));
        assert_eq!(display_number(":12.0"), Some(12));
        assert_eq!(display_number("unix:3"), Some(3));
        assert_eq!(display_number("host:0"), None);
    }

    #[test]
    fn the_picture_is_4_by_3_in_any_window() {
        assert_eq!(fit((800, 600)), (800, 600));
        assert_eq!(fit((1000, 600)), (800, 600));
        assert_eq!(fit((800, 900)), (800, 600));
    }

    #[test]
    fn a_request_counts_its_words() {
        let request = Request::new(16, 0).u16(3).u16(0).bytes(b"ABC").done();
        assert_eq!(request.len(), 12);
        assert_eq!(u16_at(&request, 2), 3);
    }

    #[test]
    fn rgb565_goes_to_24_bits() {
        let display = Display {
            stream: UnixStream::pair().unwrap().0,
            window: 0,
            gc: 0,
            root_depth: 24,
            dots: Dots {
                bits: 32,
                big_endian: false,
                red: 0xFF_0000,
                green: 0x00_FF00,
                blue: 0x00_00FF,
            },
            longest: 0,
            delete: 0,
            protocols: 0,
        };
        assert_eq!(display.pixel(0xFFFF), 0xFF_FFFF);
        assert_eq!(display.pixel(0xF800), 0xFF_0000);
        assert_eq!(display.pixel(0x07E0), 0x00_FF00);
        assert_eq!(display.pixel(0x0000), 0);
    }
}
