//! A bound on OSC strings. The parser keeps an OSC string whole until its end, with no limit,
//! so a program that opens one and never ends it (`ESC ] 52;c;` and then endless bytes) would
//! grow the app's memory without bound. The guard watches the bytes on their way to the parser:
//! an OSC string longer than [`MAX_OSC_BYTES`] is cancelled (`CAN`), and the rest of it is
//! dropped up to its end.

/// The most bytes an OSC string may hold.
pub const MAX_OSC_BYTES: usize = 64 * 1024;

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const CAN: u8 = 0x18;
const SUB: u8 = 0x1a;

/// Where the guard is in the bytes, across calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum State {
    #[default]
    Text,
    /// After an ESC.
    Escape,
    /// In an OSC string of this many bytes.
    Osc(usize),
    /// After an ESC in an OSC string.
    OscEscape,
    /// Dropping the rest of a string past the bound.
    Dropping,
    /// After an ESC while dropping.
    DroppingEscape,
}

/// Watches the bytes a screen is fed for OSC strings past the bound.
#[derive(Debug, Default)]
pub(crate) struct OscGuard {
    state: State,
}

impl OscGuard {
    /// `bytes` as the parser should have them: unchanged, unless an OSC string runs past the
    /// bound, which is cancelled there and dropped to its end.
    pub(crate) fn pass<'a>(&mut self, bytes: &'a [u8]) -> std::borrow::Cow<'a, [u8]> {
        let mut out: Option<Vec<u8>> = None;
        for (at, &byte) in bytes.iter().enumerate() {
            let keep = self.step(byte);
            match (&mut out, keep) {
                (None, Keep::Byte) => {}
                (None, keep) => {
                    let mut kept = bytes[..at].to_vec();
                    keep.push_to(&mut kept, byte);
                    out = Some(kept);
                }
                (Some(kept), keep) => keep.push_to(kept, byte),
            }
        }
        match out {
            Some(kept) => std::borrow::Cow::Owned(kept),
            None => std::borrow::Cow::Borrowed(bytes),
        }
    }

    /// Moves past `byte`; what to pass on.
    fn step(&mut self, byte: u8) -> Keep {
        let (state, keep) = match self.state {
            State::Text | State::Escape | State::OscEscape => (self.after_text(byte), Keep::Byte),
            State::Osc(len) => match byte {
                BEL | CAN | SUB => (State::Text, Keep::Byte),
                ESC => (State::OscEscape, Keep::Byte),
                _ if len >= MAX_OSC_BYTES => (State::Dropping, Keep::Cancel),
                _ => (State::Osc(len + 1), Keep::Byte),
            },
            State::Dropping => match byte {
                BEL | CAN | SUB => (State::Text, Keep::Nothing),
                ESC => (State::DroppingEscape, Keep::Nothing),
                _ => (State::Dropping, Keep::Nothing),
            },
            State::DroppingEscape => match byte {
                b'\\' => (State::Text, Keep::Nothing),
                // Another sequence starts: its ESC is passed on after all.
                _ => (self.escaped(byte), Keep::EscapeThen),
            },
        };
        self.state = state;
        keep
    }

    /// The state after `byte` outside a string, or right after an ESC.
    fn after_text(&self, byte: u8) -> State {
        match self.state {
            State::Escape | State::OscEscape => self.escaped(byte),
            _ if byte == ESC => State::Escape,
            _ => State::Text,
        }
    }

    /// The state after `byte` that follows an ESC.
    fn escaped(&self, byte: u8) -> State {
        match byte {
            b']' => State::Osc(0),
            ESC => State::Escape,
            _ => State::Text,
        }
    }
}

/// What a step passes on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    Byte,
    /// `CAN` in its place, which ends the string at the parser.
    Cancel,
    Nothing,
    /// The ESC held back while dropping, then the byte.
    EscapeThen,
}

impl Keep {
    fn push_to(self, out: &mut Vec<u8>, byte: u8) {
        match self {
            Keep::Byte => out.push(byte),
            Keep::Cancel => out.push(CAN),
            Keep::Nothing => {}
            Keep::EscapeThen => out.extend_from_slice(&[ESC, byte]),
        }
    }
}
