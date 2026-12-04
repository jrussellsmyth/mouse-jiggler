//! Splitting protocol lines into CDC packets.
//!
//! A protocol line does not fit one USB packet: a `STATUS` line with realistic
//! values is ~132 bytes, while the CDC endpoint is 64. `usb-device`'s
//! `SerialPort::write` hides that, but `embassy-usb`'s `CdcAcmClass::write_packet`
//! rejects anything longer than `max_packet_size` with `BufferOverflow` — so a
//! board that writes a line in one call sends nothing at all.
//!
//! This lives in the shared core rather than in a board crate so the chunking
//! rule is exercised by host tests. It previously lived only in the board
//! crates, behind `cfg(target_arch = "arm")`, where no test could reach it.

/// One packet of a framed line.
///
/// The final packet of a transfer may be empty: when a line's length is an
/// exact multiple of the packet size, USB bulk semantics require a
/// zero-length packet to terminate the transfer, or the host waits forever for
/// the short packet that ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Packet<'a> {
    bytes: &'a [u8],
}

impl<'a> Packet<'a> {
    /// The bytes to hand to `write_packet`; empty for a terminator.
    pub fn bytes(&self) -> &'a [u8] {
        self.bytes
    }

    pub fn is_terminator(&self) -> bool {
        self.bytes.is_empty()
    }
}

/// Frame `line` into packets no longer than `max_packet_size`.
///
/// An iterator rather than a collection, so it works in `no_std` without an
/// allocator — the board crates have no heap, and a `Vec` here would have
/// forced the chunking logic back out of the shared crate.
///
/// A `max_packet_size` of zero yields nothing, which is the only sensible
/// reading: no packet can be empty-and-real, and it cannot loop forever.
pub fn frame(line: &[u8], max_packet_size: usize) -> Frame<'_> {
    Frame {
        line,
        max_packet_size,
        index: 0,
    }
}

/// Iterator returned by [`frame`].
#[derive(Debug, Clone)]
pub struct Frame<'a> {
    line: &'a [u8],
    max_packet_size: usize,
    index: usize,
}

impl<'a> Iterator for Frame<'a> {
    type Item = Packet<'a>;

    fn next(&mut self) -> Option<Packet<'a>> {
        if self.max_packet_size == 0 {
            return None;
        }

        let chunks = if self.line.is_empty() {
            0
        } else {
            self.line.len().div_ceil(self.max_packet_size)
        };
        // One extra iteration for the zero-length terminator when the line is
        // an exact multiple of the packet size.
        let needs_terminator =
            !self.line.is_empty() && self.line.len().is_multiple_of(self.max_packet_size);
        let total = chunks + usize::from(needs_terminator);

        if self.index >= total {
            return None;
        }
        let start = self.index * self.max_packet_size;
        let end = (start + self.max_packet_size).min(self.line.len());
        let bytes = if start < self.line.len() {
            &self.line[start..end]
        } else {
            &[]
        };
        self.index += 1;
        Some(Packet { bytes })
    }
}

/// Event emitted by [`LineAssembler::feed`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineEvent<'a> {
    /// A complete, non-empty line ready for parsing.
    Line(&'a str),
    /// A line exceeded `N` bytes; the remainder up to its delimiter was dropped.
    Overflow,
}

/// Accumulates CDC packet bytes into newline/CR-delimited lines.
///
/// Lives in `firmware-core` so multi-command packets and overlong-line
/// discarding are tested on the host rather than duplicated behind
/// `cfg(target_arch = "arm")` in each board crate.
#[derive(Debug, Clone)]
pub struct LineAssembler<const N: usize> {
    line: heapless::String<N>,
    discarding: bool,
}

impl<const N: usize> Default for LineAssembler<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> LineAssembler<N> {
    pub const fn new() -> Self {
        Self {
            line: heapless::String::new(),
            discarding: false,
        }
    }

    /// Clear any partial or overflowing line (e.g. after USB disconnect).
    pub fn reset(&mut self) {
        self.line.clear();
        self.discarding = false;
    }

    /// True when bytes of an incomplete line are currently buffered.
    pub fn has_partial(&self) -> bool {
        !self.line.is_empty() || self.discarding
    }

    /// Feed one USB packet and invoke `on_event` for every complete line or
    /// overflow in order.
    pub fn feed(&mut self, bytes: &[u8], mut on_event: impl FnMut(LineEvent<'_>)) {
        for &byte in bytes {
            if byte == b'\n' || byte == b'\r' {
                if self.discarding {
                    self.discarding = false;
                    on_event(LineEvent::Overflow);
                } else if !self.line.is_empty() {
                    on_event(LineEvent::Line(self.line.as_str()));
                    self.line.clear();
                }
            } else if !self.discarding && self.line.push(byte as char).is_err() {
                self.line.clear();
                self.discarding = true;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PACKET: usize = 64;

    #[test]
    fn a_status_line_needs_several_packets() {
        use common::{JiggleConfig, JiggleMode, Response};

        let line = common::serialize_response(&Response::Status {
            config: JiggleConfig {
                enabled: true,
                mode: JiggleMode::Circle,
                period_ms: 250,
                scale_px: 200,
                return_to_home: true,
                rth_period_secs: 45,
                click_home: true,
            },
            total_jiggles: 12_345,
            uptime_secs: 67_890,
            paused: true,
            testing: true,
        });

        let packets: Vec<Packet<'_>> = frame(line.as_bytes(), PACKET).collect();
        assert!(packets.len() > 1, "a real STATUS line exceeds one packet");
        assert!(packets.iter().all(|p| p.bytes().len() <= PACKET));
    }

    #[test]
    fn framing_reassembles_byte_for_byte() {
        let line = b"STATUS enabled=1 mode=circle period_ms=250 scale_px=200 rth=1 \
rth_period=45 click_home=1 jiggles=123 uptime=456 paused=1 testing=1\r\n";
        let packets: Vec<Packet<'_>> = frame(line, PACKET).collect();
        let reassembled: Vec<u8> = packets.iter().flat_map(|p| p.bytes()).copied().collect();
        assert_eq!(reassembled, line);
    }

    #[test]
    fn a_short_line_is_one_packet_and_no_terminator() {
        let packets: Vec<Packet<'_>> = frame(b"OK\r\n", PACKET).collect();
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].bytes(), b"OK\r\n");
        assert!(!packets.iter().any(|p| p.is_terminator()));
    }

    #[test]
    fn an_exact_multiple_gets_a_zero_length_terminator() {
        let exact = [b'x'; PACKET];
        let packets: Vec<Packet<'_>> = frame(&exact, PACKET).collect();
        assert_eq!(packets.len(), 2);
        assert!(packets[1].is_terminator());

        let two_packets = [b'x'; PACKET * 2];
        let packets: Vec<Packet<'_>> = frame(&two_packets, PACKET).collect();
        assert_eq!(packets.len(), 3);
        assert!(packets.last().unwrap().is_terminator());
    }

    #[test]
    fn an_empty_line_frames_to_nothing() {
        assert_eq!(frame(&[], PACKET).count(), 0);
    }

    #[test]
    fn a_zero_packet_size_yields_nothing() {
        assert_eq!(frame(b"OK\r\n", 0).count(), 0);
    }

    #[test]
    fn every_response_round_trips() {
        use common::{JiggleConfig, Response};

        let responses = [
            Response::Ok,
            Response::Error(common::make_string("flash write failed")),
            Response::Status {
                config: JiggleConfig::default(),
                total_jiggles: 0,
                uptime_secs: 0,
                paused: false,
                testing: false,
            },
        ];
        for response in responses {
            let line = common::serialize_response(&response);
            let packets: Vec<Packet<'_>> = frame(line.as_bytes(), PACKET).collect();
            let reassembled: Vec<u8> = packets.iter().flat_map(|p| p.bytes()).copied().collect();
            assert_eq!(String::from_utf8(reassembled).unwrap(), line.as_str());
        }
    }

    #[test]
    fn line_assembler_emits_every_command_in_a_single_packet() {
        let mut asm: LineAssembler<128> = LineAssembler::new();
        let mut seen: Vec<String> = Vec::new();
        asm.feed(b"SET enabled=0\r\nSAVE\r\n", |ev| match ev {
            LineEvent::Line(s) => seen.push(s.to_string()),
            LineEvent::Overflow => panic!("unexpected overflow"),
        });
        assert_eq!(seen, vec!["SET enabled=0", "SAVE"]);
        assert!(!asm.has_partial());
    }

    #[test]
    fn line_assembler_discards_overlong_line_tail_until_delimiter() {
        let mut asm: LineAssembler<16> = LineAssembler::new();
        let mut events: Vec<Result<String, ()>> = Vec::new();
        let mut packet = vec![b'A'; 20];
        packet.extend_from_slice(b"RESET\r\nSTATUS\r\n");

        asm.feed(&packet, |ev| match ev {
            LineEvent::Line(s) => events.push(Ok(s.to_string())),
            LineEvent::Overflow => events.push(Err(())),
        });
        assert_eq!(events, vec![Err(()), Ok("STATUS".to_string())]);
    }
}
