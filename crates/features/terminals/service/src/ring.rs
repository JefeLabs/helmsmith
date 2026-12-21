//! What is kept of a terminal's output, to send again at an attach.

use std::collections::VecDeque;

/// The newest bytes of a terminal's output, at most `cap` of them.
pub(crate) struct Ring {
    bytes: VecDeque<u8>,
    cap: usize,
    /// Older bytes were dropped.
    cut: bool,
}

impl Ring {
    pub(crate) fn new(cap: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            cap,
            cut: false,
        }
    }

    /// Adds `new`, dropping the oldest bytes past the cap.
    pub(crate) fn push(&mut self, new: &[u8]) {
        self.bytes.extend(new);
        let over = self.bytes.len().saturating_sub(self.cap);
        if over > 0 {
            self.bytes.drain(..over);
            self.cut = true;
        }
    }

    /// The bytes kept, oldest first, and whether older ones were dropped.
    #[cfg(test)]
    pub(crate) fn snapshot(&self) -> (Vec<u8>, bool) {
        (self.bytes.iter().copied().collect(), self.cut)
    }
}

#[cfg(test)]
mod tests {
    use super::Ring;

    #[test]
    fn the_ring_keeps_the_newest_bytes() {
        let mut ring = Ring::new(8);
        ring.push(b"abcdef");
        ring.push(b"ghij");
        assert_eq!(ring.snapshot(), (b"cdefghij".to_vec(), true));
        ring.push(b"0123456789");
        assert_eq!(ring.snapshot(), (b"23456789".to_vec(), true));
    }

    #[test]
    fn a_ring_under_its_cap_is_whole() {
        let mut ring = Ring::new(8);
        assert_eq!(ring.snapshot(), (Vec::new(), false));
        ring.push(b"abcdef");
        assert_eq!(ring.snapshot(), (b"abcdef".to_vec(), false));
        ring.push(b"gh");
        assert_eq!(ring.snapshot(), (b"abcdefgh".to_vec(), false));
    }
}
