//! Decode the XRCE serial frames a `socat -x` bridge log recorded.
//!
//! GitHub #7814. A failing serial XRCE test printed only each transfer's size
//! and time. That says when the board and the Agent talked, not what they
//! said: whether a request reached the Agent, whether its STATUS came back,
//! and on which stream and sequence number. This decodes the bytes the bridge
//! log already holds into frames and their submessages.
//!
//! The serial framing is Micro XRCE-DDS's: `0x7e`, source and destination
//! addresses, a little-endian payload length, the payload, a CRC-16, with
//! `0x7d` escaping a `0x7e` or `0x7d` as the byte XOR `0x20`. The payload is
//! the XRCE message header (session, stream, sequence number, and a 4-byte
//! client key when the session id is below 128), then submessages, each a
//! 4-byte header and a body padded to 4 bytes.

/// One decoded frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// The bridge log's clock for the transfer the frame began in.
    pub clock: String,
    /// `true` from the Agent to the board.
    pub to_client: bool,
    pub session: u8,
    pub stream: u8,
    pub seq: u16,
    /// Each submessage, rendered: its kind and the fields that say what it
    /// asked or answered.
    pub submessages: Vec<String>,
}

impl Frame {
    /// One line: time, direction, header, submessages.
    #[must_use]
    pub fn line(&self) -> String {
        format!(
            "{} {} session={:#04x} stream={:#04x} seq={} {}",
            self.clock,
            if self.to_client {
                "agent->board"
            } else {
                "board->agent"
            },
            self.session,
            self.stream,
            self.seq,
            self.submessages.join(" ")
        )
    }
}

/// The bytes of each transfer in a `socat -x` log, with its direction and
/// clock. A header line is `> 2026/12/26 01:33:17.239292  length=2 from=0 to=1`
/// (`>` from the Agent's PTY to the board's); the hex follows on lines that
/// start with a space.
fn transfers(text: &str) -> Vec<(bool, String, Vec<u8>)> {
    let mut out: Vec<(bool, String, Vec<u8>)> = Vec::new();
    let mut current: Option<(bool, String)> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("> ").or_else(|| line.strip_prefix("< ")) {
            let mut words = rest.split_whitespace();
            let _date = words.next();
            current = words
                .next()
                .map(|clock| (line.starts_with('>'), clock.to_string()));
            continue;
        }
        let Some((to_client, clock)) = &current else {
            continue;
        };
        if !line.starts_with(' ') {
            continue;
        }
        let bytes: Vec<u8> = line
            .split_whitespace()
            .filter_map(|h| u8::from_str_radix(h, 16).ok())
            .collect();
        out.push((*to_client, clock.clone(), bytes));
    }
    out
}

/// Every frame in a `socat -x` log, in the order each direction sent them.
#[must_use]
pub fn decode(text: &str) -> Vec<Frame> {
    // Per direction: the unescaped bytes of the frame being read, and the
    // clock of the transfer it began in.
    #[derive(Default)]
    struct Reader {
        raw: Vec<u8>,
        clock: String,
        in_frame: bool,
        escaped: bool,
    }
    let mut readers = [Reader::default(), Reader::default()];
    let mut frames = Vec::new();
    for (to_client, clock, bytes) in transfers(text) {
        let r = &mut readers[usize::from(to_client)];
        for b in bytes {
            if b == 0x7e {
                // A flag always starts a frame; whatever was unfinished is
                // dropped, as the receiver drops it.
                r.raw.clear();
                r.in_frame = true;
                r.escaped = false;
                r.clock.clone_from(&clock);
                continue;
            }
            if !r.in_frame {
                continue;
            }
            if b == 0x7d {
                r.escaped = true;
                continue;
            }
            r.raw.push(if r.escaped { b ^ 0x20 } else { b });
            r.escaped = false;
            // Addresses (2) and length (2), then the payload and the CRC.
            if r.raw.len() >= 4 {
                let len = usize::from(u16::from_le_bytes([r.raw[2], r.raw[3]]));
                if r.raw.len() == 4 + len + 2 {
                    if let Some(f) = frame(&r.raw[4..4 + len], to_client, &r.clock) {
                        frames.push(f);
                    }
                    r.raw.clear();
                    r.in_frame = false;
                }
            }
        }
    }
    frames
}

fn frame(payload: &[u8], to_client: bool, clock: &str) -> Option<Frame> {
    let (&session, rest) = payload.split_first()?;
    let (&stream, rest) = rest.split_first()?;
    let seq = u16::from_le_bytes([*rest.first()?, *rest.get(1)?]);
    let mut off = if session >= 0x80 { 4 } else { 8 };
    let mut submessages = Vec::new();
    while off + 4 <= payload.len() {
        let id = payload[off];
        let flags = payload[off + 1];
        let len = usize::from(u16::from_le_bytes([payload[off + 2], payload[off + 3]]));
        let body = payload.get(off + 4..(off + 4 + len).min(payload.len()))?;
        submessages.push(submessage(id, flags & 1 == 1, body));
        off = (off + 4 + len + 3) & !3;
    }
    Some(Frame {
        clock: clock.to_string(),
        to_client,
        session,
        stream,
        seq,
        submessages,
    })
}

/// A submessage: its kind and, for the kinds that say what was asked or
/// answered, the request it names, its object, its status, or the stream
/// state.
fn submessage(id: u8, little: bool, body: &[u8]) -> String {
    let u16_at = |i: usize| -> Option<u16> {
        let b = [*body.get(i)?, *body.get(i + 1)?];
        Some(if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    };
    // A request id and an object id are raw two-byte arrays.
    let pair = |i: usize| -> Option<String> {
        Some(format!("{:02x}{:02x}", body.get(i)?, body.get(i + 1)?))
    };
    let name = match id {
        0 => "CREATE_CLIENT",
        1 => "CREATE",
        2 => "GET_INFO",
        3 => "DELETE",
        4 => "STATUS_AGENT",
        5 => "STATUS",
        6 => "INFO",
        7 => "WRITE_DATA",
        8 => "READ_DATA",
        9 => "DATA",
        10 => "ACKNACK",
        11 => "HEARTBEAT",
        12 => "RESET",
        13 => "FRAGMENT",
        14 => "TIMESTAMP",
        15 => "TIMESTAMP_REPLY",
        _ => return format!("SUBMESSAGE_{id}({} B)", body.len()),
    };
    let fields = match id {
        1..=3 => (|| Some(format!("request={} object={}", pair(0)?, pair(2)?)))(),
        5 => (|| {
            Some(format!(
                "request={} object={} status={:#04x}",
                pair(0)?,
                pair(2)?,
                body.get(4)?
            ))
        })(),
        10 => (|| {
            Some(format!(
                "first_unacked={} nack={} stream={:#04x}",
                u16_at(0)?,
                pair(2)?,
                body.get(4)?
            ))
        })(),
        11 => (|| {
            Some(format!(
                "first_unacked={} last_unacked={} stream={:#04x}",
                u16_at(0)?,
                u16_at(2)?,
                body.get(4)?
            ))
        })(),
        _ => Some(format!("{} B", body.len())),
    };
    format!("{name}({})", fields.unwrap_or_else(|| "short".to_string()))
}

#[cfg(test)]
mod tests {
    use super::decode;

    /// Frames from a passing run of the bare-metal serial talker: a CREATE
    /// answered by its STATUS and the Agent's ACKNACK in one transfer, the
    /// board's HEARTBEAT, and a frame split across two transfers.
    #[test]
    fn frames_decode_into_requests_answers_and_stream_state() {
        let text = "\
< 2027/01/02 16:19:26.991188  length=42 from=31 to=72
 7e 00 00 28 00 81 80 00 00 01 05 1e 00 00 0a 00 11 01 03 00 00 0f 00 00 00 00 01 00 00 07 00 00 00 74 61 6c 6b 65 72 00 00 00
< 2027/01/02 16:19:26.991210  length=5 from=73 to=77
 00 00 00 97 a0
> 2027/01/02 16:19:26.998347  length=41 from=26 to=66
 7e 00 00 0e 00 81 80 00 00 05 01 06 00 00 0a 00 11 00 00 2b ee 7e 00 00 0d 00 81 00 00 00 0a 01 05 00 01 00 00 00 80 2b 4c
< 2027/01/02 16:19:27.094970  length=20 from=78 to=97
 7e 00 00 0d 00 81 00 00 00 0b 01 05 00 00 00 00 00 80 1b 1c
";
        let lines: Vec<String> = decode(text).iter().map(super::Frame::line).collect();
        assert_eq!(
            lines,
            [
                "16:19:26.991188 board->agent session=0x81 stream=0x80 seq=0 \
                 CREATE(request=000a object=0011)",
                "16:19:26.998347 agent->board session=0x81 stream=0x80 seq=0 \
                 STATUS(request=000a object=0011 status=0x00)",
                "16:19:26.998347 agent->board session=0x81 stream=0x00 seq=0 \
                 ACKNACK(first_unacked=1 nack=0000 stream=0x80)",
                "16:19:27.094970 board->agent session=0x81 stream=0x00 seq=0 \
                 HEARTBEAT(first_unacked=0 last_unacked=0 stream=0x80)",
            ]
        );
    }

    /// An escaped byte is unescaped before the length counts it; an
    /// unfinished frame a new flag cuts off is dropped.
    #[test]
    fn an_escaped_byte_and_a_cut_frame() {
        // Payload `81 80 7e 00` + DELETE(request 0x7d01, object 0x0011):
        // the sequence number's low byte 0x7e and the request's 0x7d are
        // escaped on the wire.
        let text = "\
< 2027/01/02 00:00:00.000000  length=4 from=0 to=3
 7e 00 00 0c
< 2027/01/02 00:00:00.100000  length=30 from=4 to=33
 7e 00 00 0c 00 81 80 7d 5e 00 03 01 04 00 7d 5d 01 00 11 aa bb
";
        let f = decode(text);
        assert_eq!(f.len(), 1, "{f:?}");
        assert_eq!(f[0].seq, 0x7e);
        assert_eq!(f[0].submessages, ["DELETE(request=7d01 object=0011)"]);
        assert_eq!(f[0].clock, "00:00:00.100000");
    }
}
