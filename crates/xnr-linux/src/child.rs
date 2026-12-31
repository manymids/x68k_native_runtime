//! The program `xnr play` and its pipes, as windows/src/Child.cs has them.
//! crates/xnr-cli/src/play.rs has the form of the messages.

use std::io::{self, Read};

/// The longest message that is taken.
const MOST: usize = 2 * 1024 * 1024;

/// A message of `xnr play`.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    /// RGB565 dots.
    Picture {
        width: usize,
        height: usize,
        dots: Vec<u16>,
    },
    /// 16 bits, left and right, at this rate.
    Sound { rate: u32, samples: Vec<u8> },
    /// Messages of MIDI, which this window does not play.
    Midi,
    /// What came of `save` or `load`.
    Kept(String),
    /// Why it ended.
    End(String),
}

fn fill(pipe: &mut impl Read, bytes: &mut [u8]) -> bool {
    pipe.read_exact(bytes).is_ok()
}

/// The next message, or `None` at the end of the pipe or on one that is broken.
pub fn read(pipe: &mut impl Read) -> Option<Message> {
    let mut head = [0u8; 16];
    if !fill(pipe, &mut head) {
        return None;
    }
    let word = |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
    let length = word(12) as usize;
    if length > MOST {
        return None;
    }
    let mut body = vec![0u8; length];
    if !fill(pipe, &mut body) {
        return None;
    }
    let text = || String::from_utf8_lossy(&body).into_owned();
    Some(match &head[..4] {
        b"XNRP" => {
            let width = usize::from(u16::from_le_bytes([head[4], head[5]]));
            let height = usize::from(u16::from_le_bytes([head[6], head[7]]));
            if width == 0 || height == 0 || width * height * 2 != length {
                return None;
            }
            let dots = body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|two| u16::from_le_bytes(*two))
                .collect();
            Message::Picture {
                width,
                height,
                dots,
            }
        }
        b"XNRS" if length.is_multiple_of(4) => Message::Sound {
            rate: word(4),
            samples: body,
        },
        b"XNRM" => Message::Midi,
        b"XNRT" => Message::Kept(text()),
        b"XNRE" => Message::End(text()),
        _ => return None,
    })
}

/// What `xnr play` says of a state, for the player, as windows/src/States.cs has it.
pub fn state_words(said: &str) -> String {
    match said {
        "saved" => return "途中を保存しました".to_string(),
        "loaded" => return "途中から再開しました".to_string(),
        _ => {}
    }
    let mut parts = said.splitn(3, ": ");
    let what = if parts.next() == Some("not saved") {
        "途中を保存できません"
    } else {
        "途中から再開できません"
    };
    let kind = parts.next().unwrap_or("");
    let more = parts.next().unwrap_or("");
    let why = match kind {
        "writing" => "ゲームがファイルに書いている最中です。少し進めてからもう一度どうぞ",
        "files" => "ゲームが、あとで開き直せないファイルを開いています",
        "damaged" => "保存したファイルが壊れています",
        "version" => "別の版の XNR で保存したものです",
        "other" => {
            "プログラム、メモリーの大きさ、フォント、ドライブのどれかが保存したときと違います"
        }
        "changed" => "ゲームが開いていたファイルが、なくなったか変わりました",
        "lost" => "読み込みの途中で失敗したので止めました",
        _ => more,
    };
    format!("{what}：{why}")
}

/// Reads every message until the end, and hands them on.
pub fn read_all(mut pipe: impl Read, mut hand: impl FnMut(Message) -> bool) -> io::Result<()> {
    while let Some(message) = read(&mut pipe) {
        let end = matches!(message, Message::End(_));
        if !hand(message) || end {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(kind: &[u8; 4], a: u32, b: u32, body: &[u8]) -> Vec<u8> {
        let mut bytes = kind.to_vec();
        bytes.extend_from_slice(&a.to_le_bytes());
        bytes.extend_from_slice(&b.to_le_bytes());
        bytes.extend_from_slice(&(body.len() as u32).to_le_bytes());
        bytes.extend_from_slice(body);
        bytes
    }

    #[test]
    fn the_messages_of_xnr_play_are_read() {
        let mut pipe = Vec::new();
        // A picture of 2 by 1: its size is two words of 16 bits.
        pipe.extend(message(b"XNRP", 2 | 1 << 16, 7, &[0x00, 0xF8, 0xE0, 0x07]));
        pipe.extend(message(b"XNRS", 62500, 0, &[1, 0, 2, 0]));
        pipe.extend(message(b"XNRT", 0, 0, b"saved"));
        pipe.extend(message(b"XNRE", 0, 0, b"exit 0"));
        let mut got = Vec::new();
        read_all(pipe.as_slice(), |one| {
            got.push(one);
            true
        })
        .unwrap();
        assert_eq!(
            got,
            [
                Message::Picture {
                    width: 2,
                    height: 1,
                    dots: vec![0xF800, 0x07E0]
                },
                Message::Sound {
                    rate: 62500,
                    samples: vec![1, 0, 2, 0]
                },
                Message::Kept("saved".to_string()),
                Message::End("exit 0".to_string()),
            ]
        );
    }

    #[test]
    fn a_picture_of_the_wrong_size_ends_it() {
        let pipe = message(b"XNRP", 2 | 2 << 16, 0, &[0; 4]);
        assert_eq!(read(&mut pipe.as_slice()), None);
    }
}
