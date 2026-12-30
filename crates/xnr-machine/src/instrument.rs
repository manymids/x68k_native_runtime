//! What a MIDI instrument has been told, so that another one can be told the same
//! when a machine goes on from a state.

use std::collections::BTreeMap;

/// Puts the bytes on the wire together into messages.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Messages {
    /// The status byte, which stays for the next message of a channel. 0 is none.
    status: u8,
    data: Vec<u8>,
}

/// No message for all kinds of a maker is longer. The rest of one is lost.
const LONGEST: usize = 1 << 14;
const EXCLUSIVE: u8 = 0xF0;

impl Messages {
    /// The message that ends with this byte.
    pub fn take(&mut self, byte: u8) -> Option<Vec<u8>> {
        match byte {
            // The clock and its like may come inside of others.
            0xF8..=0xFF => return Some(vec![byte]),
            0xF7 => {
                let whole = self.status == EXCLUSIVE && self.data.len() < LONGEST;
                let data = std::mem::take(&mut self.data);
                self.status = 0;
                return whole.then(|| [&[EXCLUSIVE][..], &data, &[0xF7]].concat());
            }
            0x80.. => {
                self.status = byte;
                self.data.clear();
            }
            _ if self.status == 0 => return None,
            _ if self.data.len() < LONGEST => self.data.push(byte),
            _ => return None,
        }
        let length = match self.status {
            0xC0..=0xDF | 0xF1 | 0xF3 => 1,
            0x80..=0xEF | 0xF2 => 2,
            EXCLUSIVE => return None,
            _ => 0,
        };
        if self.data.len() < length {
            return None;
        }
        let message = [&[self.status][..], &self.data].concat();
        self.data.clear();
        if self.status >= EXCLUSIVE {
            self.status = 0;
        }
        Some(message)
    }

    /// The bytes after which another one is as far as this.
    fn begun(&self) -> impl Iterator<Item = u8> + '_ {
        let status = (self.status != 0).then_some(self.status);
        status.into_iter().chain(self.data.iter().copied())
    }
}

/// Controllers that say which parameter the next data are for, and the data.
const DATA_HIGH: u8 = 6;
const DATA_LOW: u8 = 38;
const PARAMETER: [u8; 4] = [98, 99, 100, 101];
/// Controllers from here on are orders that are over at once.
const ORDERS: u8 = 120;
const RESET_CONTROLLERS: u8 = 121;

/// Bytes of messages of the makers that are remembered. An MT-32 with all its
/// own timbres takes about half as many.
const EXCLUSIVES: usize = 1 << 16;

#[derive(Debug, Clone, Default)]
struct Channel {
    /// By number. They stay in the order of the numbers, which has the bank
    /// before all others.
    controllers: BTreeMap<u8, u8>,
    program: Option<u8>,
    pressure: Option<u8>,
    bend: Option<(u8, u8)>,
    /// The parameter that is chosen, as the four controllers have it.
    chosen: [Option<u8>; 4],
    /// The data of each parameter that got any.
    parameters: BTreeMap<Chosen, (Option<u8>, Option<u8>)>,
}

/// Whether it is a registered one, and its number.
type Chosen = (bool, u8, u8);

#[derive(Debug, Clone, Default)]
pub struct Instrument {
    messages: Messages,
    channels: [Channel; 16],
    /// Messages of the makers, each once: a later one for the same place takes
    /// that of the one before.
    exclusives: Vec<Vec<u8>>,
}

impl Channel {
    fn control(&mut self, number: u8, value: u8) {
        if let Some(at) = PARAMETER.iter().position(|one| *one == number) {
            // The two kinds take turns.
            let others = if at < 2 { 2..4 } else { 0..2 };
            self.chosen[others].fill(None);
            self.chosen[at] = Some(value);
            return;
        }
        match number {
            DATA_HIGH | DATA_LOW => {
                let [a, b, c, d] = self.chosen;
                let chosen = match (a.zip(b), c.zip(d)) {
                    (Some((low, high)), _) => (false, high, low),
                    (_, Some((low, high))) if (high, low) != (127, 127) => (true, high, low),
                    _ => return,
                };
                let data = self.parameters.entry(chosen).or_default();
                if number == DATA_HIGH {
                    data.0 = Some(value);
                } else {
                    data.1 = Some(value);
                }
            }
            RESET_CONTROLLERS => {
                // Volume, place and what the makers added stay.
                let gone = |number: u8| matches!(number, 1 | 2 | 11 | 64..=67);
                self.controllers.retain(|number, _| !gone(*number));
                (self.pressure, self.bend, self.chosen) = (None, None, [None; 4]);
            }
            ORDERS.. => {}
            _ => {
                self.controllers.insert(number, value);
            }
        }
    }

    fn tell(&self, channel: u8, out: &mut Vec<u8>) {
        let mut control = |number: u8, value: u8| out.extend([0xB0 | channel, number, value]);
        for (number, value) in &self.controllers {
            control(*number, *value);
        }
        for ((registered, high, low), (first, second)) in &self.parameters {
            let [low_number, high_number] = if *registered { [100, 101] } else { [98, 99] };
            control(high_number, *high);
            control(low_number, *low);
            for (number, value) in [(DATA_HIGH, first), (DATA_LOW, second)] {
                if let Some(value) = value {
                    control(number, *value);
                }
            }
        }
        if !self.parameters.is_empty() {
            control(101, 127);
            control(100, 127);
        }
        for (number, value) in PARAMETER.iter().zip(self.chosen) {
            if let Some(value) = value {
                control(*number, value);
            }
        }
        if let Some(program) = self.program {
            out.extend([0xC0 | channel, program]);
        }
        if let Some(pressure) = self.pressure {
            out.extend([0xD0 | channel, pressure]);
        }
        if let Some((low, high)) = self.bend {
            out.extend([0xE0 | channel, low, high]);
        }
    }
}

/// The part of a message of a maker that says what it is for: all but the data,
/// the sum and the end. Roland's has the address at 5 to 7.
fn place(message: &[u8]) -> &[u8] {
    match message {
        [EXCLUSIVE, 0x41, _, _, 0x12, _, _, _, ..] => &message[..8],
        _ => message,
    }
}

/// Whether it sets an instrument back to how it was when it was switched on.
fn is_reset(message: &[u8]) -> bool {
    match message {
        // GM on and off, and GM 2.
        [EXCLUSIVE, 0x7E, _, 0x09, ..] => true,
        // GS reset, and the reset of an MT-32.
        [EXCLUSIVE, 0x41, _, 0x42, 0x12, 0x40, 0x00, 0x7F, ..] => true,
        [EXCLUSIVE, 0x41, _, 0x16, 0x12, 0x7F, ..] => true,
        // XG on.
        [EXCLUSIVE, 0x43, _, 0x4C, 0x00, 0x00, 0x7E, ..] => true,
        _ => false,
    }
}

impl Instrument {
    pub fn take(&mut self, byte: u8) {
        let Some(message) = self.messages.take(byte) else {
            return;
        };
        let channel = &mut self.channels[usize::from(message[0] & 0x0F)];
        match message[..] {
            [0xB0..=0xBF, number, value] => channel.control(number, value),
            [0xC0..=0xCF, program] => channel.program = Some(program),
            [0xD0..=0xDF, pressure] => channel.pressure = Some(pressure),
            [0xE0..=0xEF, low, high] => channel.bend = Some((low, high)),
            [EXCLUSIVE, ..] => self.exclusive(message),
            _ => {}
        }
    }

    fn exclusive(&mut self, message: Vec<u8>) {
        if is_reset(&message) {
            self.channels = Default::default();
            self.exclusives.clear();
        }
        let same = |one: &Vec<u8>| one.len() == message.len() && place(one) == place(&message);
        self.exclusives.retain(|one| !same(one));
        self.exclusives.push(message);
        let mut held: usize = self.exclusives.iter().map(Vec::len).sum();
        while held > EXCLUSIVES {
            held -= self.exclusives.remove(0).len();
        }
    }

    /// The bytes that bring another instrument to where this one is. Notes that
    /// sound are not among them.
    pub fn told(&self) -> Vec<u8> {
        let mut out = self.exclusives.concat();
        for (number, channel) in self.channels.iter().enumerate() {
            channel.tell(number as u8, &mut out);
        }
        out.extend(self.messages.begun());
        out
    }
}

xnr_types::keep!(Messages { status, data });
xnr_types::keep!(Channel {
    controllers,
    program,
    pressure,
    bend,
    chosen,
    parameters
});
xnr_types::keep!(Instrument {
    messages,
    channels,
    exclusives
});

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(bytes: &[u8]) -> Vec<Vec<u8>> {
        let mut messages = Messages::default();
        bytes
            .iter()
            .filter_map(|byte| messages.take(*byte))
            .collect()
    }

    fn after(bytes: &[u8]) -> Instrument {
        let mut instrument = Instrument::default();
        bytes.iter().for_each(|byte| instrument.take(*byte));
        instrument
    }

    #[test]
    fn bytes_become_messages() {
        // A status that stays, and a clock in the middle.
        assert_eq!(
            messages(&[1, 0x90, 60, 0xF8, 100, 62, 0, 0xC1, 5, 6]),
            [
                &[0xF8][..],
                &[0x90, 60, 100],
                &[0x90, 62, 0],
                &[0xC1, 5],
                &[0xC1, 6]
            ]
        );
        // The message of a maker ends the status, and one that is cut is lost.
        assert_eq!(
            messages(&[0x90, 0xF0, 1, 2, 0xF7, 60, 100, 0xF0, 3, 0x80, 1, 2, 0xF7]),
            [&[0xF0, 1, 2, 0xF7][..], &[0x80, 1, 2]]
        );
        assert_eq!(messages(&[0xF6, 0xF3, 1, 2]), [&[0xF6][..], &[0xF3, 1]]);
        let endless = [&[0xF0][..], &[0; LONGEST + 5], &[0xF7, 0x90, 1, 2]].concat();
        assert_eq!(messages(&endless), [[0x90, 1, 2]]);
    }

    #[test]
    fn another_instrument_is_told_the_same() {
        let bytes = [
            &[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7][..],
            // Volume twice, the bank and the program, and a note.
            &[0xB2, 7, 100, 7, 90, 0, 8, 0xC2, 33, 0x92, 60, 100],
            // The range of the bend, then the bend.
            &[0xB2, 101, 0, 100, 0, 6, 12, 0xE2, 0, 80, 0xD2, 9],
        ]
        .concat();
        let instrument = after(&bytes);
        let told = instrument.told();
        assert_eq!(
            messages(&told),
            [
                &[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7][..],
                &[0xB2, 0, 8],
                &[0xB2, 7, 90],
                &[0xB2, 101, 0],
                &[0xB2, 100, 0],
                &[0xB2, 6, 12],
                &[0xB2, 101, 127],
                &[0xB2, 100, 127],
                &[0xB2, 100, 0],
                &[0xB2, 101, 0],
                &[0xC2, 33],
                &[0xD2, 9],
                &[0xE2, 0, 80],
            ]
        );
        assert_eq!(after(&told).told(), told);
        assert!(Instrument::default().told().is_empty());
    }

    #[test]
    fn a_message_that_has_begun_is_ended_by_the_next_byte() {
        for bytes in [&[0x93, 60][..], &[0xF0, 0x41, 0x10], &[0x93, 60, 1]] {
            let told = after(bytes).told();
            let mut messages = Messages::default();
            assert!(told.iter().all(|byte| messages.take(*byte).is_none()));
            assert_eq!(messages, after(bytes).messages);
        }
    }

    #[test]
    fn a_reset_forgets_and_the_same_place_is_told_once() {
        let roland = |address: u8, value: u8| {
            [
                0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x01, address, value, 0, 0xF7,
            ]
        };
        let instrument = after(&[roland(1, 5), roland(2, 6), roland(1, 7)].concat());
        assert_eq!(instrument.told(), [roland(2, 6), roland(1, 7)].concat());
        let reset = [
            0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0, 0x41, 0xF7,
        ];
        let mut instrument = after(&[&roland(1, 5)[..], &[0xC0, 1]].concat());
        reset.iter().for_each(|byte| instrument.take(*byte));
        assert_eq!(instrument.told(), reset);
        // However much there is, only so much is kept.
        let mut instrument = Instrument::default();
        for number in 0..2_000u32 {
            let mut message = vec![0xF0, 0x7D, (number & 0x7F) as u8, (number >> 7) as u8];
            message.extend([0; 100]);
            message.push(0xF7);
            message.iter().for_each(|byte| instrument.take(*byte));
        }
        let told = instrument.told();
        assert!(told.len() <= EXCLUSIVES && told.len() > EXCLUSIVES - 200);
        assert_eq!(told[told.len() - 105..][2..4], [(1_999 & 0x7F) as u8, 15]);
    }

    #[test]
    fn controllers_are_set_back_as_the_order_says() {
        let instrument = after(&[0xB0, 7, 80, 11, 50, 64, 127, 121, 0, 123, 0]);
        assert_eq!(instrument.told(), [0xB0, 7, 80, 0xB0]);
    }
}
