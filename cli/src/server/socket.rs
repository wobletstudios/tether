use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use sha1::{Digest, Sha1};
use std::io::{self, Read, Write};

const HANDSHAKE_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const LARGEST_MESSAGE: usize = 256 * 1024 * 1024;

const CONTINUATION: u8 = 0x0;
const TEXT: u8 = 0x1;
const BINARY: u8 = 0x2;
const CLOSE: u8 = 0x8;
const PING: u8 = 0x9;
const PONG: u8 = 0xA;

struct Frame {
    last: bool,
    opcode: u8,
    payload: Vec<u8>,
}

pub fn accept_key(key: &str) -> String {
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(HANDSHAKE_GUID.as_bytes());
    STANDARD.encode(hasher.finalize())
}

pub fn read_message<S: Read + Write>(stream: &mut S) -> io::Result<Option<Vec<u8>>> {
    let mut message = Vec::new();
    loop {
        let frame = read_frame(stream)?;
        match frame.opcode {
            TEXT | BINARY | CONTINUATION => {
                message.extend_from_slice(&frame.payload);
                if message.len() > LARGEST_MESSAGE {
                    return Err(io::Error::other("a message is larger than tether accepts"));
                }
                if frame.last {
                    return Ok(Some(message));
                }
            }
            CLOSE => {
                let _ = write_frame(stream, CLOSE, &[]);
                return Ok(None);
            }
            PING => write_frame(stream, PONG, &frame.payload)?,
            _ => {}
        }
    }
}

pub fn write_message<S: Write>(stream: &mut S, payload: &[u8]) -> io::Result<()> {
    write_frame(stream, BINARY, payload)
}

fn read_frame<S: Read>(stream: &mut S) -> io::Result<Frame> {
    let mut start = [0; 2];
    stream.read_exact(&mut start)?;

    let length = match start[1] & 0x7f {
        126 => {
            let mut bytes = [0; 2];
            stream.read_exact(&mut bytes)?;
            u16::from_be_bytes(bytes) as usize
        }
        127 => {
            let mut bytes = [0; 8];
            stream.read_exact(&mut bytes)?;
            u64::from_be_bytes(bytes) as usize
        }
        short => short as usize,
    };
    if length > LARGEST_MESSAGE {
        return Err(io::Error::other("a frame is larger than tether accepts"));
    }

    let mut mask = [0; 4];
    let masked = start[1] & 0x80 != 0;
    if masked {
        stream.read_exact(&mut mask)?;
    }

    let mut payload = vec![0; length];
    stream.read_exact(&mut payload)?;
    if masked {
        for (index, byte) in payload.iter_mut().enumerate() {
            *byte ^= mask[index % 4];
        }
    }

    Ok(Frame {
        last: start[0] & 0x80 != 0,
        opcode: start[0] & 0x0f,
        payload,
    })
}

fn write_frame<S: Write>(stream: &mut S, opcode: u8, payload: &[u8]) -> io::Result<()> {
    let mut frame = vec![0x80 | opcode];
    match payload.len() {
        length if length < 126 => frame.push(length as u8),
        length if length <= u16::MAX as usize => {
            frame.push(126);
            frame.extend_from_slice(&(length as u16).to_be_bytes());
        }
        length => {
            frame.push(127);
            frame.extend_from_slice(&(length as u64).to_be_bytes());
        }
    }
    stream.write_all(&frame)?;
    stream.write_all(payload)?;
    stream.flush()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Cursor;

    pub struct Wire {
        pub incoming: Cursor<Vec<u8>>,
        pub outgoing: Vec<u8>,
    }

    impl Read for Wire {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            self.incoming.read(buffer)
        }
    }

    impl Write for Wire {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.outgoing.write(buffer)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    pub fn masked(first: u8, payload: &[u8]) -> Vec<u8> {
        let mask = [1, 2, 3, 4];
        let mut frame = vec![first];
        match payload.len() {
            length if length < 126 => frame.push(0x80 | length as u8),
            length => {
                frame.push(0x80 | 126);
                frame.extend_from_slice(&(length as u16).to_be_bytes());
            }
        }
        frame.extend_from_slice(&mask);
        frame.extend(
            payload
                .iter()
                .enumerate()
                .map(|(index, byte)| byte ^ mask[index % 4]),
        );
        frame
    }

    fn wire(incoming: Vec<u8>) -> Wire {
        Wire {
            incoming: Cursor::new(incoming),
            outgoing: Vec::new(),
        }
    }

    #[test]
    fn the_accept_key_is_the_one_the_standard_gives() {
        assert_eq!(
            accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }

    #[test]
    fn a_text_frame_is_taken_as_raw_bytes() {
        let bytes = [0, 159, 255, b'a'];

        let message = read_message(&mut wire(masked(0x80 | TEXT, &bytes))).unwrap();

        assert_eq!(message.as_deref(), Some(&bytes[..]));
    }

    #[test]
    fn a_message_split_across_frames_comes_back_whole() {
        let mut incoming = masked(BINARY, b"one ");
        incoming.extend(masked(0x80 | PING, b"still there?"));
        incoming.extend(masked(0x80 | CONTINUATION, b"two"));
        let mut wire = wire(incoming);

        let message = read_message(&mut wire).unwrap();

        assert_eq!(message.as_deref(), Some(&b"one two"[..]));
        assert_eq!(wire.outgoing[0], 0x80 | PONG);
    }

    #[test]
    fn a_close_frame_ends_the_messages() {
        let mut wire = wire(masked(0x80 | CLOSE, &[]));

        assert_eq!(read_message(&mut wire).unwrap(), None);
        assert_eq!(wire.outgoing, [0x80 | CLOSE, 0]);
    }

    #[test]
    fn a_long_message_is_written_with_a_long_length() {
        let mut wire = wire(Vec::new());

        write_message(&mut wire, &vec![7; 70_000]).unwrap();

        assert_eq!(&wire.outgoing[..2], [0x80 | BINARY, 127]);
        assert_eq!(wire.outgoing.len(), 2 + 8 + 70_000);
    }

    #[test]
    fn a_stream_that_ends_inside_a_frame_is_an_error() {
        let mut cut = masked(0x80 | BINARY, b"whole");
        cut.truncate(cut.len() - 2);

        assert!(read_message(&mut wire(cut)).is_err());
    }
}
